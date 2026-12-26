"""P5-0: the command form's vectors, one or more per durable method, and owner item 6's.

Encodes, from docs/work/2-s2.md §1.2, §1.4, §1.10, §2 and §6 and the P5 spec
(docs/work/2-p5.md, "P5-0: bytes, errata and vectors") alone, the request and
digest of every durable command at `method_version` 1, and the ops a command
builds where the vector names them. It reads no Rust code or output. B5's
published fixture ops (docs/research/2026-11-24-b5-vectors/vectors.json) and
S2's vectors (docs/research/2026-12-02-s2-vectors/vectors.json) are read as
data. Owner item 6's vectors are item6.py's (vectors_item6.json), which uses
S1's record generator (docs/research/2026-12-05-s1-record-vectors/).

Standard library only (SHA-256 from hashlib). Nothing is signed: the P5
fixture grant gH needs the root key and an Ed25519 signer, which the tests
supply. Run from the repository root:

    python3 docs/research/2026-12-15-p5-vectors/gen_vectors.py [--check]

Without --check it writes vectors.json and vectors_item6.json next to this
file; with it, it compares its output with both files byte for byte. It
refuses to run under `python -O`, which would drop the imported S1 module's
asserts; its own checks are explicit (`check`). It exits 0 only if every
check passes:

- C1-C5 and E1-E4 of S2 §1.10 are reproduced from their inputs;
- B5's grant bodies g1, g2, g4, g7 re-encode from their §F fields, so gH's
  body uses the same encoding;
- every command decodes strictly back to its typed input, field by field,
  and passes the field validator; its session's author is the one S2 §1.2
  binds in its store, or the vector expects `AuthorNotBound`;
- every built op is derived from the command's typed input over the B5
  bodies' own `parents` and `auth_deps`, and matches its stated literal
  expectation (dependency names, body length), B5's body where B5 has one
  (C6 is `e1`; the construction checks rebuild `AN3` and `t0`), or the review's
  cross-check (AC1 at base {t0} under g1);
- every not-encodable case fails the strict decoder for its stated reason;
  every argument rejection gets its stated answer from the field validator;
- no two encodable vectors share a digest;
- owner item 6's checks (item6.py).

Single implementation: these are Claude's vectors. The gate is P5-1's Rust
encoder (Codex) reproducing them byte for byte.
"""
import sys

if not __debug__:
    sys.exit("gen_vectors.py: refusing to run under python -O, which removes the imported S1 generator's asserts")
sys.dont_write_bytecode = True  # importing item6.py and S1's generator leaves no __pycache__

import hashlib  # noqa: E402
import importlib.util  # noqa: E402
import json  # noqa: E402
import os  # noqa: E402
import struct  # noqa: E402

HERE = os.path.dirname(os.path.abspath(__file__))
RESEARCH = os.path.join(HERE, "..")
L0 = os.path.join(RESEARCH, "2026-11-24-b5-vectors", "vectors.json")
S2V = os.path.join(RESEARCH, "2026-12-02-s2-vectors", "vectors.json")
OUT = os.path.join(HERE, "vectors.json")

_spec = importlib.util.spec_from_file_location("item6", os.path.join(HERE, "item6.py"))
item6 = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(item6)
check = item6.check
CheckFailed = item6.CheckFailed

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
ACTOR_ROOT = bytes(32)

# B5 §B.4
KIND = {"person": 0x01, "agent": 0x02, "external editor": 0x03, "plugin": 0x04, "peer": 0x05}
CAP = {"TEXT": 0x0001, "TREE": 0x0002, "UNDO_OWN": 0x0004, "UNDO_ANY": 0x0008, "ANCHOR": 0x0010}
ALL_CAPS = 0x001F
# B5 §A.6 payload tags
P_INSERT, P_DELETE, P_MOVE, P_UNDO, P_REVERT, P_ANCHOR, P_GRANT, P_REVOCATION = (
    0x01, 0x02, 0x03, 0x04, 0x05, 0x10, 0x11, 0x12)

# The P5 fixture grant gH's intent: outside B5's 1-75 (§F, "Intents") and this script's 1000 and 2001-2018.
GH_INTENT = 3001
GU_INTENT = 3002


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
    """`set32(F)`: a count, then the IDs strictly increasing by raw bytes. The input must
    already be in that order: the typed emitter writes sets as they are."""
    ids = list(ids)
    check(all(len(i) == 32 for i in ids), "set32: an ID is not 32 bytes")
    check(all(a < b for a, b in zip(ids, ids[1:])), "set32: not strictly increasing")
    return u32(len(ids)) + b"".join(ids)


def idset(ids):
    """A set given in any order, written strictly increasing."""
    return set32(sorted(ids))


def intent(n):
    """IntentId::from_u64: 8 zero bytes, then n big-endian (B5 §F)."""
    return bytes(8) + u64(n)


def actor(name):
    """B5 §F's actors: the ASCII name, zero-padded to 32 bytes."""
    b = name.encode("ascii")
    return b + bytes(32 - len(b))


def sha(tag, b):
    return hashlib.sha256(tag + b).digest()


def digest(request):
    return sha(TAG_REQUEST_DIGEST, request)


# ------------------------------------------------------------ the typed catalog (P5-0's args table, S2 §6)
def Bv(branch, base, intent_id):
    """A typed `B`: the base is a set, kept sorted."""
    return {"branch": branch, "base": tuple(sorted(base)), "intent": intent_id}


# Each method's parameters, in S2 §6's order, with their wire types.
SCHEMA = {
    "doc.create": [("parent", "id32"), ("B", "B"), ("name", "str")],
    "dir.create": [("parent", "id32"), ("B", "B"), ("name", "str")],
    "tree.rename": [("node", "id32"), ("B", "B"), ("name", "str")],
    "tree.move": [("node", "id32"), ("B", "B"), ("dst", "id32")],
    "tree.delete": [("node", "id32"), ("B", "B")],
    "tree.restore": [("node", "id32"), ("B", "B"), ("dst", "id32")],
    "doc.edit": [("doc", "id32"), ("B", "B"), ("merge", "flag"), ("input", "input")],
    "anchor.create": [("B", "B"), ("name", "str"), ("message", "str")],
    "undo.intent": [("B", "B"), ("target_author", "id32"), ("target_intent", "id16")],
    "redo.ops": [("B", "B"), ("targets", "set32")],
    "branch.alias.put": [("name", "str"), ("expected", "opt16"), ("to", "id16"), ("intent", "id16")],
    "branch.alias.remove": [("name", "str"), ("expected", "id16"), ("intent", "id16")],
}
TREE_NODE_METHODS = ("tree.rename", "tree.move", "tree.delete", "tree.restore")
TREE_NAME_METHODS = ("doc.create", "dir.create", "tree.rename")


def enc_field(ftype, v):
    if ftype == "id32":
        check(len(v) == 32, "id32")
        return v
    if ftype == "id16":
        check(len(v) == 16, "id16")
        return v
    if ftype == "str":
        return string(v)
    if ftype == "B":
        check(len(v["branch"]) == 16 and len(v["intent"]) == 16, "B")
        return v["branch"] + set32(v["base"]) + v["intent"]
    if ftype == "flag":
        return u8(1 if v else 0)
    if ftype == "opt16":
        return u8(0) if v is None else u8(1) + enc_field("id16", v)
    if ftype == "set32":
        return set32(v)
    if ftype == "input":
        kind, val = v
        if kind == "splices":
            return u8(INPUT_SPLICES) + u32(len(val)) + b"".join(
                u32(pos) + u32(ln) + string(text) for pos, ln, text in val)
        check(kind == "whole", "input kind")
        return u8(INPUT_WHOLE) + string(val)
    raise ValueError(ftype)


def encode_args(method, typed):
    check(set(typed) == {f for f, _ in SCHEMA[method]}, method + ": typed fields")
    return b"".join(enc_field(t, typed[f]) for f, t in SCHEMA[method])


def command(repo, method, author, args, method_version=1):
    check(1 <= len(method) <= 64 and all(c in "abcdefghijklmnopqrstuvwxyz0123456789._-" for c in method), "method")
    return (u16(REQUEST_VERSION) + repo + u8(FORM_COMMAND) + string(method)
            + u16(method_version) + author + args)


def signed_entry(repo, frames):
    check(len(frames) > 0, "an entry has frames")
    return u16(REQUEST_VERSION) + repo + u8(FORM_SIGNED_ENTRY) + u32(len(frames)) + b"".join(
        blob(f) for f in frames)


# ------------------------------------------------------------ the strict decoder (P5-1's obligations)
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
        return tuple(ids)

    def field(self, ftype):
        if ftype == "id32":
            return self.take(32)
        if ftype == "id16":
            return self.take(16)
        if ftype == "str":
            return self.str_()
        if ftype == "B":
            return {"branch": self.take(16), "base": self.set32(), "intent": self.take(16)}
        if ftype == "flag":
            f = self.num(">B", 1)
            if f > 1:
                raise DecodeError("flag")
            return f == 1
        if ftype == "opt16":
            tag = self.num(">B", 1)
            if tag not in (0, 1):
                raise DecodeError("option tag")
            return self.take(16) if tag == 1 else None
        if ftype == "set32":
            return self.set32()
        if ftype == "input":
            tag = self.num(">B", 1)
            if tag == INPUT_SPLICES:
                return ("splices", [(self.num(">I", 4), self.num(">I", 4), self.str_())
                                    for _ in range(self.num(">I", 4))])
            if tag == INPUT_WHOLE:
                return ("whole", self.str_())
            raise DecodeError("input tag")
        raise ValueError(ftype)

    def end(self):
        if self.i != len(self.d):
            raise DecodeError("trailing bytes")


def decode_command(req):
    """Decodes a command request strictly; returns (repo, method, author, typed args) or raises."""
    r = Reader(req)
    if r.num(">H", 2) != REQUEST_VERSION:
        raise DecodeError("request version")
    repo = r.take(32)
    if r.num(">B", 1) != FORM_COMMAND:
        raise DecodeError("not a command")
    method = r.str_()
    if r.num(">H", 2) != 1:
        raise DecodeError("method_version is not 1")
    author = r.take(32)
    if method not in SCHEMA:
        raise DecodeError("unknown method")
    typed = {f: r.field(t) for f, t in SCHEMA[method]}
    r.end()
    return repo, method, author, typed


# ------------------------------------------------------------ the field validator (P5-0's field-bounds table)
def validate(method, typed):
    """The fields in the method's parameter order; the first failing field is reported.
    Returns None, or the answer as the vectors state it."""
    for f, _ in SCHEMA[method]:
        v = typed[f]
        if f == "node" and method in TREE_NODE_METHODS and v in (ROOT, TRASH):
            return "InvalidParams (ReservedNode) on node"
        if f == "name" and method in TREE_NAME_METHODS:
            b = v.encode("utf-8")
            if not 1 <= len(b) <= 255 or "/" in v or "\0" in v or v in (".", ".."):
                return "InvalidParams (InvalidName) on name"
        if f == "name" and method == "anchor.create":
            if not 1 <= len(v.encode("utf-8")) <= 255:
                return "InvalidParams (InvalidName) on name"
        if f == "message" and len(v.encode("utf-8")) > 16384:
            return "InvalidParams (MessageTooLong) on message"
        if f == "name" and method.startswith("branch.alias.") and v == "main":
            return "AliasReserved"  # S2 §6.3; no other alias-name bound is specified (README, open point)
        if f == "input" and v[0] == "splices":
            sp = v[1]
            if any(p + n > q for (p, n, _), (q, _, _) in zip(sp, sp[1:])):
                return "SplicesOutOfOrder"
    return None


# ------------------------------------------------------------ B5 bodies (B5 §A.3, §A.6, §B.4)
def op_body(repo, target, branch, signer, author, grant, intent_id, parents, auth_deps, payload):
    check(not set(parents) & set(auth_deps), "parents and auth_deps overlap")
    return (u16(1) + repo + target + branch + signer + author
            + (u8(0) if grant is None else u8(1) + grant) + intent_id
            + idset(parents) + idset(auth_deps) + payload)


def grant_payload(grantee, authors, main, proposals, caps, lease, enrolment, label):
    """B5 §B.4's Grant body; `authors` are (actor name, kind, label), `proposals` 'none', 'any' or
    a list of BranchIds."""
    entries = sorted((actor(a), KIND[k], lb) for a, k, lb in authors)
    check(all(x[0] < y[0] for x, y in zip(entries, entries[1:])), "grant authors repeat")
    out = grantee + u32(len(entries)) + b"".join(a + u8(k) + string(lb) for a, k, lb in entries)
    out += u8(main)
    if isinstance(proposals, str):
        out += {"none": u8(0), "any": u8(1)}[proposals]
    else:  # set<BranchId>: a count, then 16-byte IDs strictly increasing
        br = sorted(proposals)
        check(all(len(b) == 16 for b in br) and all(a < b for a, b in zip(br, br[1:])), "proposal branches")
        out += u8(2) + u32(len(br)) + b"".join(br)
    out += u16(caps) + u64(lease) + (u8(0) if enrolment is None else u8(1) + enrolment) + string(label)
    return u8(P_GRANT) + out


def parse_body(body):
    """The envelope of a B5 body, its payload kind, and a Grant's or Revocation's fields."""
    r = Reader(body)
    o = {"rules": r.num(">H", 2), "repo": r.take(32)}
    t = r.num(">B", 1)
    o["target"] = ("Repo", None) if t == 0 else ("Tree", None) if t == 1 else ("Doc", r.take(32))
    check(t in (0, 1, 2), "target tag")
    o["branch"], o["signer"], o["author"] = r.take(16), r.take(32), r.take(32)
    o["grant"] = r.take(32) if r.num(">B", 1) == 1 else None
    o["intent"] = r.take(16)
    o["parents"], o["auth_deps"] = r.set32(), r.set32()
    o["kind"] = r.num(">B", 1)
    if o["kind"] == P_GRANT:
        g = {"grantee": r.take(32), "authors": []}
        for _ in range(r.num(">I", 4)):
            g["authors"].append((r.take(32), r.num(">B", 1), r.str_()))
        g["main"] = r.num(">B", 1)
        pt = r.num(">B", 1)
        g["proposals"] = "none" if pt == 0 else "any" if pt == 1 else tuple(
            r.take(16) for _ in range(r.num(">I", 4)))
        g["caps"], g["lease"] = r.num(">H", 2), r.num(">Q", 8)
        g["enrolment"] = r.take(32) if r.num(">B", 1) == 1 else None
        g["label"] = r.str_()
        r.end()
        o["grant_fields"] = g
    elif o["kind"] == P_REVOCATION:
        o["revokes"] = r.take(32)
    return o


class Ledger:
    """The ops of B5's L0 vectors and the P5 fixture ops, by name, with their dependency edges
    parsed from their bodies."""

    def __init__(self, bodies):
        self.body = dict(bodies)
        self.id = {n: sha(TAG_OP_ID, b) for n, b in self.body.items()}
        self.name = {v: n for n, v in self.id.items()}
        check(len(self.name) == len(self.id), "two ops share an OpId")
        self.op = {n: parse_body(b) for n, b in self.body.items()}
        for n, o in self.op.items():
            for d in o["parents"] + o["auth_deps"]:
                check(d in self.name, "%s depends on an op outside the ledger" % n)
        self._past = {}

    def deps(self, n):
        o = self.op[n]
        return [self.name[d] for d in o["parents"] + o["auth_deps"]]

    def past(self, n):
        """ledger_past(n): the closure of parents ∪ auth_deps, without n."""
        if n not in self._past:
            out, todo = set(), list(self.deps(n))
            while todo:
                d = todo.pop()
                if d not in out:
                    out.add(d)
                    todo.extend(self.deps(d))
            self._past[n] = out
        return self._past[n]

    def replay_past(self, n):
        """The closure of parents only."""
        out, todo = set(), [self.name[p] for p in self.op[n]["parents"]]
        while todo:
            d = todo.pop()
            if d not in out:
                out.add(d)
                todo.extend(self.name[p] for p in self.op[d]["parents"])
        return out

    def covers(self, a, b):
        """covers_L(a, b), inclusive."""
        return a == b or b in self.past(a)

    def closure(self, names):
        out = set(names)
        for n in names:
            out |= self.past(n)
        return out

    def max_l(self, names):
        """max_L: the members no other member covers."""
        return {n for n in names if not any(m != n and self.covers(m, n) for m in names)}

    def doc_heads(self, base, doc, branch):
        """The base's document heads: the doc's ops in closure(base), visible on the branch, not in
        another one's replay past."""
        ops = {n for n in self.closure(base) if self.op[n]["target"] == ("Doc", self.id[doc])
               and self.op[n]["branch"] in (MAIN, branch)}
        return {n for n in ops if not any(n in self.replay_past(m) for m in ops if m != n)}

    def minimal_auth_deps(self, witnesses, parents):
        """S2 §2.6: the witnesses, minus every one already in the ledger_past of the op's parents
        (or a parent itself) or of another witness."""
        covered = set()
        for p in parents:
            covered |= self.past(p) | {p}
        for w in witnesses:
            covered |= self.past(w)
        return {w for w in witnesses if w not in covered}


class Store:
    """A store: its admitted ops and its host key (S2 §1.2, §2.6)."""

    def __init__(self, name, ledger, ops, host_key, key_names):
        self.name, self.lg, self.ops, self.host = name, ledger, list(ops), host_key
        self.key_name = key_names
        for n in self.ops:
            check(all(d in self.ops for d in ledger.deps(n)), "%s: %s's dependency is not admitted" % (name, n))
        self.revoked = {ledger.name[ledger.op[n]["revokes"]] for n in self.ops
                        if ledger.op[n]["kind"] == P_REVOCATION}

    def contains(self, base, branch):
        """S2 §2.1's containment: every explicit head admitted here and visible on `branch` (B5 §B.3:
        text and tree ops only; `vis(p, MAIN)` iff `branch(p) = MAIN`, else `branch(p) ∈ {b, MAIN}`).
        Governance ops have no branch view, so a grant is never a visible head."""
        for i in base:
            n = self.lg.name.get(i)
            if n is None:
                return False
            o = self.lg.op[n]
            if n not in self.ops or o["target"][0] not in ("Doc", "Tree") or o["branch"] not in (MAIN, branch):
                return False
        return True

    def host_grants(self):
        return [n for n in self.ops if self.lg.op[n]["kind"] == P_GRANT
                and self.lg.op[n]["grant_fields"]["grantee"] == self.host and n not in self.revoked]

    def bound_author(self):
        """S2 §1.2 with D121 (4): of the authors of the host key's admitted, unrevoked grants, the only one
        that is named as anything but an external editor, unless it is named as an external editor too."""
        entries = [(a, k) for g in self.host_grants() for a, k, _ in self.lg.op[g]["grant_fields"]["authors"]]
        editors = {a for a, k in entries if k == KIND["external editor"]}
        others = {a for a, k in entries if k != KIND["external editor"]}
        return others.pop() if len(others) == 1 and not others & editors else None

    def signing_grant(self, author, branch, cap):
        """S2 §2.6's candidates (no lease or clock in these stores: every lease is 0). Exactly one here."""
        c = []
        for g in self.host_grants():
            f = self.lg.op[g]["grant_fields"]
            if branch == MAIN:
                covered = f["main"] == 1
            elif isinstance(f["proposals"], str):
                covered = f["proposals"] == "any"
            else:
                covered = branch in f["proposals"]
            if author in [a for a, _, _ in f["authors"]] and covered and f["caps"] & cap == cap:
                check(f["lease"] == 0, "a lease in a fixture store")
                c.append(g)
        check(len(c) == 1, "%s: %d signing candidates" % (self.name, len(c)))
        return c[0]

    def describe(self):
        return {"admitted": self.ops, "host_key": self.key_name[self.host],
                "bound_author": None if self.bound_author() is None else
                self.bound_author().rstrip(b"\0").decode("ascii"),
                "host_key_grants": self.host_grants()}


# ------------------------------------------------------------ building a command's ops (S2 §2)
def build_doc_ops(lg, store, repo, author, typed, kinds):
    """`doc.edit` (one splice) or `undo.intent`, on the base's document heads (S2 §2.2, §2.4).
    `kinds` is a list of (payload, doc, capability), each built on the same `parents` (a replace's
    Delete and Insert)."""
    b = typed["B"]
    doc, cap = kinds[0][1], kinds[0][2]
    check(all(k[1] == doc for k in kinds), "one document")
    base = [lg.name[i] for i in b["base"]]
    parents = lg.doc_heads(base, lg.name[doc], b["branch"])
    grant = store.signing_grant(author, b["branch"], cap)
    witnesses = {grant, lg.name[doc]}  # the grant and the document's creating move (S2 §2.6)
    deps = lg.minimal_auth_deps(witnesses, parents)
    signer = store.host
    out = []
    for payload, _, _ in kinds:
        body = op_body(repo, u8(0x02) + doc, b["branch"], signer, author, lg.id[grant], b["intent"],
                       [lg.id[p] for p in parents], [lg.id[d] for d in deps], payload)
        out.append((body, sorted(parents, key=lambda n: lg.id[n]), sorted(deps, key=lambda n: lg.id[n])))
    return out


def edit_payloads(lg, store, typed):
    """One splice of `doc.edit`, as S2 §2.2 encodes it: a Delete, then an Insert at the gap a replace
    uses. A replace's Insert goes to the left gap: a vector that builds a single-character replace
    checks that its `C`'s document heads are its base's (C7), so that gap is clean."""
    kind, sp = typed["input"]
    check(kind == "splices" and len(sp) == 1, "one splice")
    pos, ln, text = sp[0]
    out = []
    if ln:
        out.append(u8(P_DELETE) + u32(pos) + u32(ln))
    if text:
        k = pos if ln <= 1 else pos + 1
        out.append(u8(P_INSERT) + u32(k) + string(text))
    return [(p, typed["doc"], CAP["TEXT"]) for p in out]


def undo_targets(lg, base, branch, target_author, target_intent):
    """S2 §2.4: the primary ops of `(target_author, target_intent)` in `view(closure(base), branch)`:
    in the base's closure and visible on the branch (B5 §B.3: a MAIN op is visible everywhere, a
    proposal's op only on its own branch), as `doc_heads` filters them."""
    return sorted(n for n in lg.closure(base) if lg.op[n]["author"] == target_author
                  and lg.op[n]["intent"] == target_intent and lg.op[n]["kind"] in (P_INSERT, P_DELETE, P_MOVE)
                  and lg.op[n]["branch"] in (MAIN, branch))


def build_undo(lg, store, repo, author, typed):
    """`undo.intent` (S2 §2.4), from its typed input: the targets are the base's ops of
    `(target_author, target_intent)`; one control op per DAG they are in (one here, a document);
    the payload is `Undo(target_author, target_intent)`."""
    b = typed["B"]
    base = [lg.name[i] for i in b["base"]]
    targets = undo_targets(lg, base, b["branch"], typed["target_author"], typed["target_intent"])
    check(targets, "undo.intent: EmptyUndo (no op of the intent in the base's view)")
    dags = {lg.op[n]["target"] for n in targets}
    check(len(dags) == 1 and next(iter(dags))[0] == "Doc", "undo.intent: one document DAG in the base")
    doc = next(iter(dags))[1]
    own = typed["target_author"] == author
    payload = u8(P_UNDO) + typed["target_author"] + typed["target_intent"]
    return build_doc_ops(lg, store, repo, author, typed,
                         [(payload, doc, CAP["UNDO_OWN"] if own else CAP["UNDO_ANY"])])


def build_anchor(lg, store, repo, author, typed):
    """Owner item 3 (g): empty `parents`, `auth_deps = max_L({grant} ∪ base)`, the payload's
    Frontier as given."""
    b = typed["B"]
    grant = store.signing_grant(author, b["branch"], CAP["ANCHOR"])
    base = [lg.name[i] for i in b["base"]]
    deps = lg.max_l(set(base) | {grant})
    payload = u8(P_ANCHOR) + string(typed["name"]) + string(typed["message"]) + set32(b["base"])
    body = op_body(repo, u8(0x00), b["branch"], store.host, author, lg.id[grant], b["intent"], [],
                   [lg.id[d] for d in deps], payload)
    return [(body, [], sorted(deps, key=lambda n: lg.id[n]))]


def main():
    check_mode = "--check" in sys.argv[1:]
    with open(L0) as f:
        l0 = json.load(f)
    with open(S2V) as f:
        s2v = json.load(f)

    key = {n: bytes.fromhex(h) for n, h in l0["keys"].items()}
    key_name = {v: n for n, v in key.items()}
    r1 = bytes.fromhex(l0["repos"]["R1"])
    b5_intent = {n: intent(v) for n, v in l0["intents"].items()}
    ops = l0["ops"]
    for n in ops:  # every L0 OpId recomputes from its body (B5 §A.4)
        check(sha(TAG_OP_ID, bytes.fromhex(ops[n]["body"])).hex() == ops[n]["op_id"], n)

    # ---- B5's grant payload, checked on g1, g2, g4 and g7 against their published bodies
    def root_grant(intent_id, parents, deps, **fields):
        return op_body(r1, u8(0x00), MAIN, key["R"], ACTOR_ROOT, None, intent_id, parents, deps,
                       grant_payload(**fields))

    pre = {n: bytes.fromhex(ops[n]["body"]) for n in ops}
    tx = sha(TAG_OP_ID, pre["tX"])
    g1_req_digest = bytes.fromhex(l0["g1_request"]["digest"])
    grant_rows = {  # B5 §F's rows, field by field
        "g1": root_grant(b5_intent["g1"], [], [], grantee=key["D1"], authors=[("E", "external editor", "E"),
                         ("P", "person", "P")], main=1, proposals="any", caps=ALL_CAPS, lease=0, enrolment=None,
                         label="laptop"),
        "g2": root_grant(b5_intent["g2"], [], [], grantee=key["K"], authors=[("A", "agent", "A")], main=0,
                         proposals=[BRANCH_B], caps=CAP["TEXT"] | CAP["TREE"] | CAP["UNDO_OWN"], lease=0,
                         enrolment=None, label="agent"),
        "g4": root_grant(b5_intent["g4"], [], [], grantee=key["D2"], authors=[("P", "person", "P")], main=1,
                         proposals="none", caps=CAP["TEXT"] | CAP["UNDO_OWN"], lease=0, enrolment=g1_req_digest,
                         label="phone"),
        "g7": root_grant(b5_intent["g7"], [], [tx], grantee=key["D4"], authors=[("U1", "person", "U1")], main=1,
                         proposals="none", caps=CAP["TEXT"], lease=0, enrolment=None, label="user"),
    }
    for n, body in grant_rows.items():
        check(body == pre[n], "B5's %s does not re-encode from its §F fields" % n)

    # ---- the P5 fixture grant gH: K hosts a session bound to P
    g1_id = sha(TAG_OP_ID, pre["g1"])
    gh_fields = dict(grantee=key["K"], authors=[("P", "person", "P")], main=1, proposals="any", caps=ALL_CAPS,
                     lease=0, enrolment=None, label="host")
    gh = root_grant(intent(GH_INTENT), [g1_id], [], **gh_fields)
    # ---- the P5 fixture grant gU: a second person for D1, so that a D1 session has two (D121)
    gu_fields = dict(gh_fields, grantee=key["D1"], authors=[("U1", "person", "U1")], label="second")
    gu = root_grant(intent(GU_INTENT), [g1_id], [], **gu_fields)
    lg = Ledger(dict(pre, gH=gh, gU=gu))
    oid = lg.id
    # By hand: the envelope is 140 bytes with no parents (g1: 140 + a 136-byte payload = 276), plus 32 for
    # the parent g1; the payload is tag 1, grantee 32, count 4, one author 32 + 1 + 4 + 1, main 1, proposals 1,
    # caps 2, lease 8, enrolment 1, label 4 + 4 = 96.
    check(len(gh) == 140 + 32 + 96, "gH's body is %d bytes, not 268" % len(gh))
    # gU's author label is one byte longer, and so are the two of its own label.
    check(len(gu) == len(gh) + 1 + 2, "gU's body is %d bytes, not 271" % len(gu))
    k_users = [n for n in lg.op if lg.op[n]["signer"] == key["K"] or (
        lg.op[n]["kind"] == P_GRANT and lg.op[n]["grant_fields"]["grantee"] == key["K"])]
    # Among L0's encoded ops only; B5 §F's k2, k3, k4 and gB also use K and are in no store here either.
    check(sorted(k_users) == ["g2", "gH", "k1", "uA"], "the ops using K: %s" % sorted(k_users))

    stores = {
        "store_S": Store("store_S", lg, ["g1", "gH", "c0", "t0", "m1"], key["K"], key_name),
        "store_S0": Store("store_S0", lg, ["g1", "gU", "g4", "c0", "t0", "m1"], key["D1"], key_name),
        "store_S1": Store("store_S1", lg, ["g1", "g4", "c0", "t0", "m1"], key["D1"], key_name),
        "store_C6": Store("store_C6", lg, ["g1", "c0", "t0", "tX", "g7"], key["D4"], key_name),
        "store_C7": Store("store_C7", lg, ["g1", "g4", "c0", "t0"], key["D2"], key_name),
    }
    for s in ("store_S", "store_C6", "store_C7"):
        check(not set(k_users) & set(stores[s].ops) - {"gH"}, s + ": another op uses K")
    check(stores["store_S"].bound_author() == actor("P"), "store_S binds P")
    # gH, the one grant store_S's vectors sign under: MAIN with TREE, ANCHOR and UNDO_OWN, and branch B
    # for the alias put (S2 §6.3 needs a grant covering B, no capability)
    for br, cap in ((MAIN, CAP["TREE"]), (MAIN, CAP["ANCHOR"]), (MAIN, CAP["UNDO_OWN"]), (BRANCH_B, 0)):
        check(stores["store_S"].signing_grant(actor("P"), br, cap) == "gH", "store_S: gH does not cover a vector")
    # The r2 re-review's case: k1, on branch B, is no undo target on MAIN, and is one on B
    k1 = lg.op["k1"]
    check(k1["branch"] == BRANCH_B, "k1 is on branch B")
    check(undo_targets(lg, ["k1"], MAIN, k1["author"], k1["intent"]) == [], "a branch-B op is an undo target on MAIN")
    check(undo_targets(lg, ["k1"], BRANCH_B, k1["author"], k1["intent"]) == ["k1"], "k1 is no undo target on B")
    check(stores["store_S0"].bound_author() is None, "store_S0 binds no author (g1 names P, and gU names U1)")
    check(stores["store_S1"].bound_author() == actor("P"), "store_S1 binds P (g1's other author is a file editor)")
    check(stores["store_C6"].bound_author() == actor("U1"), "store_C6 binds U1")
    check(stores["store_C7"].bound_author() == actor("P"), "store_C7 binds P")

    # ---- names for the JSON
    names = {v: n for n, v in oid.items()}
    names.update({ROOT: "ROOT", TRASH: "TRASH", MAIN: "MAIN", BRANCH_B: "B", BRANCH_C: "C"})
    intent_name = {intent(v): "%s (%d)" % (n, v) for n, v in l0["intents"].items()}

    def show(v, ftype=None):
        if isinstance(v, dict):
            return {"branch": show(v["branch"]), "base": [show(i) for i in v["base"]],
                    "intent": intent_name.get(v["intent"], int.from_bytes(v["intent"], "big"))}
        if isinstance(v, (bytes, bytearray)):
            if ftype == "id16" and len(v) == 16 and v not in names:
                return intent_name.get(v, int.from_bytes(v, "big"))
            if len(v) == 32 and v.rstrip(b"\0") and v not in names and all(32 < c < 127 for c in v.rstrip(b"\0")):
                return v.rstrip(b"\0").decode("ascii")
            return names.get(bytes(v), bytes(v).hex())
        if isinstance(v, tuple) and len(v) == 2 and v[0] in ("splices", "whole"):
            return {v[0]: [list(s) for s in v[1]] if v[0] == "splices" else v[1]}
        if isinstance(v, (tuple, list)):
            return [show(i) for i in v]
        return v

    def show_args(method, typed):
        return {f: show(typed[f], t) for f, t in SCHEMA[method]}

    out = {
        "spec": "docs/work/2-p5.md, P5-0 (signed D56, 2026-12-16); docs/work/2-s2.md §1.2, §1.4, §1.10, §2, §6",
        "inputs": {
            "repo": "R1 of the L0 vectors",
            "ops": "B5's L0 fixture ops (docs/research/2026-11-24-b5-vectors/vectors.json), read as data; their "
                   "dependency edges are parsed from their bodies",
            "intents": "IntentId::from_u64(n): 8 zero bytes, then n big-endian; B5's fixture intents by their L0 numbers",
            "actors": "B5's actors: the ASCII name zero-padded to 32 bytes",
            "branches": "MAIN = 0x00 x 16; B = 0x42 x 16; C = 0x43 x 16 (B5 §F)",
        },
        "p5_fixture_ops": {
            "gH": {
                "label": "a P5 fixture, not one of B5's",
                "fields": "Grant: grantee K; authors P (person, \"P\"); main 1; proposals any; caps all five; "
                          "lease 0; enrolment none; label \"host\" | Repo | MAIN | root | intent %d | parents {g1} "
                          "(the governance heads, S2 §6.2) | auth_deps none" % GH_INTENT,
                "body": gh.hex(), "body_len": len(gh), "op_id": oid["gH"].hex(),
                "signature": None,
                "note": "the root key signs it (B5 §A.4); this standard-library script signs nothing, so the tests "
                        "sign gH with the root seed 0x01 x 32 and an Ed25519 signer",
            },
            "gU": {
                "label": "a P5 fixture, not one of B5's: a second person for D1 (D121)",
                "fields": "Grant: grantee D1; authors U1 (person, \"U1\"); main 1; proposals any; caps all five; "
                          "lease 0; enrolment none; label \"second\" | Repo | MAIN | root | intent %d | parents {g1} "
                          "| auth_deps none" % GU_INTENT,
                "body": gu.hex(), "body_len": len(gu), "op_id": oid["gU"].hex(),
                "signature": None,
                "note": "signed by the tests, as gH is",
            },
        },
        "stores": {n: s.describe() for n, s in stores.items()},
        "reproduced": {},
        "commands": {},
        "construction_checks": {},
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
    c1 = {"doc": oid["c0"], "B": Bv(MAIN, [oid["t0"]], intent(1000)), "merge": False,
          "input": ("splices", [(0, 0, "hi "), (3, 2, "\u00e9")])}
    mine = {
        "E1": signed_entry(r1, [g1f]),
        "E2": signed_entry(r1, [g1f, g2f]),
        "E3": signed_entry(r1, [g2f, g1f]),
        "E4": signed_entry(r1, [bytes(g1x)]),
        "C1": command(r1, "doc.edit", p, encode_args("doc.edit", c1)),
        "C2": command(r1, "doc.edit", actor("Q"), encode_args("doc.edit", c1)),
        "C3": command(r1, "doc.edit", p, encode_args("doc.edit", dict(c1, merge=True))),
        "C4": command(r1, "doc.edit", p, encode_args("doc.edit", dict(c1, input=("splices", [(0, 0, "hi "), (3, 2, "e\u0301")])))),
        "C5": command(r1, "doc.edit", p, encode_args("doc.edit", dict(c1, input=("whole", "hi \u00e9c\n")))),
    }
    c_typed = {"C1": (p, c1), "C2": (actor("Q"), c1), "C3": (p, dict(c1, merge=True)),
               "C4": (p, dict(c1, input=("splices", [(0, 0, "hi "), (3, 2, "e\u0301")]))),
               "C5": (p, dict(c1, input=("whole", "hi \u00e9c\n")))}
    for name, (au, ty) in c_typed.items():
        check(decode_command(mine[name]) == (r1, "doc.edit", au, ty), name + " does not decode back")
    for name, req in mine.items():
        pub = s2v["signed_entries" if name[0] == "E" else "commands"][name]
        check(req.hex() == pub["request"] and digest(req).hex() == pub["digest"], name + " is not S2's")
        out["reproduced"][name] = {"request_len": len(req), "digest": digest(req).hex()}

    # ---- the command vectors
    def built_json(built, expect):
        """`expect`: per op, (parents, auth_deps, body_len), stated by hand."""
        check(len(built) == len(expect), "built op count")
        res = []
        for (body, parents, deps), (e_par, e_dep, e_len) in zip(built, expect):
            check(parents == sorted(e_par, key=lambda n: oid[n]) and deps == sorted(e_dep, key=lambda n: oid[n])
                  and len(body) == e_len,
                  "built op: parents %s, auth_deps %s, %d bytes; expected %s, %s, %d" % (
                      parents, deps, len(body), e_par, e_dep, e_len))
            res.append({"body": body.hex(), "body_len": len(body), "op_id": sha(TAG_OP_ID, body).hex(),
                        "parents": parents, "auth_deps": deps})
        return res

    def put(name, method, author, typed, store, expected, note="", built=None):
        args = encode_args(method, typed)
        req = command(r1, method, author, args)
        repo_d, method_d, author_d, typed_d = decode_command(req)
        check(repo_d == r1 and method_d == method and author_d == author, name + ": header does not decode back")
        for f, _ in SCHEMA[method]:
            check(typed_d[f] == typed[f], "%s: field %s decodes to %r, not %r" % (name, f, typed_d[f], typed[f]))
        check(validate(method, typed) is None, name + ": a field fails its bound")
        st = stores[store]
        if "B" in typed and not expected.startswith("AuthorNotBound"):
            check(st.contains(typed["B"]["base"], typed["B"]["branch"]),
                  name + ": a base head is not admitted and visible on the branch (S2 §2.1: UnknownBase)")
        bound = st.bound_author()
        if expected.startswith("AuthorNotBound"):
            check(bound is None, name + ": the store binds an author")
        else:
            check(bound == author, name + ": the session's bound author is not the command's")
        check(name not in out["commands"], name + " twice")
        e = {"method": method, "method_version": 1, "author": author.rstrip(b"\0").decode("ascii"),
             "args": show_args(method, typed), "store": store, "expected": expected, "note": note,
             "request": req.hex(), "request_len": len(req), "digest": digest(req).hex()}
        if built is not None:
            e["built_ops"] = built
        out["commands"][name] = e
        return req

    S = "store_S"
    S_EXP = " Signed by K under gH."
    tree_b = Bv(MAIN, [oid["m1"]], intent(2001))

    put("T1", "doc.create", p, {"parent": ROOT, "B": tree_b, "name": "new.md"}, S,
        "committed: one Move New Doc under ROOT named \"new.md\"; the detail holds the new node's ID, its OpId." + S_EXP)
    put("T2", "dir.create", p, {"parent": ROOT, "B": tree_b, "name": "notes"}, S,
        "committed: one Move New Dir under ROOT named \"notes\"." + S_EXP,
        "T1's arguments, intent included, but the method and the name: the node kind is in the method name")
    put("T3", "tree.rename", p, {"node": oid["c0"], "B": Bv(MAIN, [oid["m1"]], intent(2003)), "name": "renamed.md"},
        S, "committed: one Move of c0 keeping C's parent ROOT, named \"renamed.md\"." + S_EXP,
        "c0 is in closure({m1}), so it is in the base")
    put("T4", "tree.move", p, {"node": oid["m1"], "B": Bv(MAIN, [oid["m1"]], intent(2004)), "dst": oid["c0"]}, S,
        "rejected, recorded: NotADirectoryTarget{dst} (c0 is a placed document; S2 §2.5)")
    put("T5", "tree.delete", p, {"node": oid["m1"], "B": Bv(MAIN, [oid["m1"]], intent(2005))}, S,
        "committed: one Move of m1 to TRASH named \"a.md\" (C's name)." + S_EXP)
    put("T6", "tree.move", p, {"node": oid["m1"], "B": Bv(MAIN, [oid["m1"]], intent(2005)), "dst": TRASH}, S,
        "committed: delete's checks and effect (S2 §2.5)." + S_EXP,
        "T5's node, base and intent as tree.move(m1, TRASH): a distinct request, with its own digest")
    put("T7", "tree.restore", p, {"node": oid["m1"], "B": Bv(MAIN, [oid["m1"]], intent(2006)), "dst": ROOT}, S,
        "rejected, recorded: NotTrashedInBase (the base shows m1 under ROOT; S2 §2.5)")

    # C6: B5's e1 as a command. D4 is the host key, U1 the session's author, g7 the grant.
    # parents = the base's doc heads {t0}; witnesses {g7, c0}; c0 is in t0's past and in g7's
    # (g7 -> tX -> t0 -> c0), so auth_deps = {g7}.
    c6 = {"doc": oid["c0"], "B": Bv(MAIN, [oid["t0"]], b5_intent["e1"]), "merge": False,
          "input": ("splices", [(1, 1, "")])}
    c6_built = build_doc_ops(lg, stores["store_C6"], r1, actor("U1"), c6, edit_payloads(lg, stores["store_C6"], c6))
    check(c6_built[0][0] == pre["e1"], "C6's built op is not e1")
    put("C6", "doc.edit", actor("U1"), c6, "store_C6",
        "committed: one op, B5's e1 (OpId %s)" % ops["e1"]["op_id"],
        "a valid edit; its op is built from this typed input and is e1's body byte for byte",
        built_json(c6_built, [(["t0"], ["g7"], 277)]))

    # C7: parents {t0}; witnesses {g4, c0}. c0 is covered only by the parent t0 (g4 has no
    # dependencies), so auth_deps = {g4}. A replace builds its Delete, then its Insert at the left gap 1.
    c7 = {"doc": oid["c0"], "B": Bv(MAIN, [oid["t0"]], intent(1000)), "merge": False,
          "input": ("splices", [(1, 1, "\U0001F642")])}
    check(lg.doc_heads(stores["store_C7"].ops, "c0", MAIN) == {"t0"}, "C7: C's doc heads are its base's")
    put("C7", "doc.edit", p, c7, "store_C7", "committed: b replaced by U+1F642 (text \"a\U0001F642\")",
        "a valid replace whose text is 4 bytes of UTF-8 and one scalar; positions count scalars; c0 is a witness "
        "covered only by a parent",
        built_json(build_doc_ops(lg, stores["store_C7"], r1, p, c7, edit_payloads(lg, stores["store_C7"], c7)),
                   [(["t0"], ["g4"], 277), (["t0"], ["g4"], 281)]))

    # C8: U+0000 in doc.edit text is legal (S2 §4.2). One Insert at the end; parents {t0}, auth_deps {g4}.
    c8 = {"doc": oid["c0"], "B": Bv(MAIN, [oid["t0"]], intent(2015)), "merge": False,
          "input": ("splices", [(2, 0, "\0")])}
    put("C8", "doc.edit", p, c8, "store_C7", "committed: U+0000 inserted at the end (text \"ab\\u0000\")",
        "U+0000 in doc.edit text, a legal case",
        built_json(build_doc_ops(lg, stores["store_C7"], r1, p, c8, edit_payloads(lg, stores["store_C7"], c8)),
                   [(["t0"], ["g4"], 278)]))

    # AC1: anchor.create with an empty base, now under gH: parents empty, auth_deps = max_L({gH} ∪ ∅) = {gH},
    # the payload's Frontier empty. It is not AN3 (signer K, grant gH).
    ac1 = {"B": Bv(MAIN, [], b5_intent["AN3"]), "name": "empty", "message": ""}
    ac1_built = build_anchor(lg, stores[S], r1, p, ac1)
    check(ac1_built[0][0] != pre["AN3"], "AC1 is AN3")
    put("AC1", "anchor.create", p, ac1, S,
        "committed: one Anchor on the repository DAG, parents none, auth_deps {gH}, an empty Frontier. Not B5's AN3, "
        "whose signer is D1 and grant g1." + S_EXP,
        "an empty base is legal for anchor.create; owner item 3 (g)'s construction",
        built_json(ac1_built, [([], ["gH"], 222)]))

    # AC2: a non-empty anchor base {t0} under gH. By hand: ledger_past(t0) = {c0, g1} and ledger_past(gH) = {g1};
    # neither covers the other, so max_L({gH, t0}) = {gH, t0}; the payload's Frontier stays {t0}.
    ac2 = {"B": Bv(MAIN, [oid["t0"]], intent(2016)), "name": "at-t0", "message": ""}
    ac2_built = build_anchor(lg, stores[S], r1, p, ac2)
    check(ac2_built[0][2] == ["t0", "gH"], "AC2: max_L({gH, t0}), in raw OpId order (t0 0aac3d8f... < gH 176cb959...)")
    put("AC2", "anchor.create", p, ac2, S,
        "committed: one Anchor, parents none, auth_deps {gH, t0}, Frontier {t0}." + S_EXP,
        "a non-empty anchor base: max_L({gH} ∪ {t0}) = {gH, t0}, since neither is in the other's ledger past; the "
        "base appears twice in the body",
        built_json(ac2_built, [([], ["gH", "t0"], 286)]))

    # AC3: a base of two IDs, {t0, m1}: a text op and a tree op, both admitted and on MAIN, neither in the other's
    # ledger past (ledger_past(t0) = {c0, g1}; m1 is a tree Move). The only vector whose command base holds more
    # than one ID: B's base and the payload's Frontier, each a set32 of two, in raw OpId order; auth_deps =
    # max_L({gH} ∪ {t0, m1}) = {gH, t0, m1}. A grant is no base head (S2 §2.1, B5 §B.3), so gH stays out of it.
    ac3 = {"B": Bv(MAIN, [oid["m1"], oid["t0"]], intent(2017)), "name": "at-t0-m1", "message": ""}
    check(len(ac3["B"]["base"]) == 2, "AC3: a base of two IDs")
    ac3_built = build_anchor(lg, stores[S], r1, p, ac3)
    put("AC3", "anchor.create", p, ac3, S,
        "committed: one Anchor, parents none, auth_deps {gH, t0, m1}, Frontier {t0, m1}." + S_EXP,
        "a command base of two IDs, in B and in the payload's Frontier, each in raw OpId order",
        built_json(ac3_built, [([], ["gH", "t0", "m1"], 353)]))

    # UN1: parents = the base's doc heads {t0}; witnesses {gH, c0}; c0 is covered only by the parent t0
    # (ledger_past(gH) = {g1}), so auth_deps = {gH}.
    un1 = {"B": Bv(MAIN, [oid["t0"]], intent(2008)), "target_author": p, "target_intent": b5_intent["t0"]}
    un1_built = build_undo(lg, stores[S], r1, p, un1)
    put("UN1", "undo.intent", p, un1, S, "committed: one Undo(P, t0) on Doc(c0), parents {t0}, auth_deps {gH}." + S_EXP,
        "c0 is a witness covered only by a parent", built_json(un1_built, [(["t0"], ["gH"], 317)]))
    put("RD1", "redo.ops", p, {"B": Bv(MAIN, [oid["t0"]], intent(2009)), "targets": ()}, S,
        "rejected, recorded: InvalidRevert (an empty redo.ops set; owner item 3 (h))")
    put("AL1", "branch.alias.put", p, {"name": "draft", "expected": None, "to": BRANCH_B, "intent": intent(2010)}, S,
        "committed with no ops: draft -> B (gH covers B: proposals any)")
    put("AL2", "branch.alias.put", p, {"name": "draft", "expected": BRANCH_B, "to": BRANCH_C, "intent": intent(2011)},
        S, "rejected, recorded: AliasChanged (draft is free in store_S, and expected is B)")
    put("AL3", "branch.alias.remove", p, {"name": "draft", "expected": BRANCH_B, "intent": intent(2012)}, S,
        "rejected, recorded: AliasChanged (draft is free in store_S)")

    # NB1: two persons. D1's admitted, unrevoked grants g1 and gU name P and U1, so the session binds no author.
    put("NB1", "doc.create", p, {"parent": ROOT, "B": Bv(MAIN, [oid["m1"]], intent(2014)), "name": "new.md"},
        "store_S0", "AuthorNotBound, unrecorded (§1.5 row 5)",
        "two persons under one key: a D1 session cannot bind P; nothing is signed or recorded")
    # DA1: the same without gU. g1 also names E, an external editor, so P is the only author (D121).
    put("DA1", "doc.create", p, {"parent": ROOT, "B": Bv(MAIN, [oid["m1"]], intent(2018)), "name": "new.md"},
        "store_S1", "committed: one Move New Doc under ROOT named \"new.md\", by P. It is signed by D1 under g1.",
        "NB1's arguments but for the intent: a person beside an external editor is the session's author")

    methods = {v["method"] for v in out["commands"].values()}
    check(len(methods) == 12, "every method has a vector: %s" % sorted(methods))

    # ---- construction checks: built ops alone, no session
    def construct(name, typed, builder, expect, b5_name=None, cross=None, note="", who=("D1", "P", "g1")):
        built = builder(typed)
        res = built_json(built, expect)
        if b5_name:
            check(built[0][0] == pre[b5_name], "%s's built op is not B5's %s" % (name, b5_name))
        if cross:
            check(res[0]["body_len"] == cross[0] and res[0]["op_id"].startswith(cross[1]),
                  "%s: %d bytes, %s; the review's cross-check is %d, %s" % (
                      name, res[0]["body_len"], res[0]["op_id"][:16], cross[0], cross[1]))
        out["construction_checks"][name] = {
            "label": "a construction check, not a session vector: the op built from this typed input, signer, "
                     "author and grant, with no session binding",
            "signer": who[0], "author": who[1], "grant": who[2], "method": typed[0], "args": show_args(*typed),
            "built_ops": res,
            "equals": b5_name, "cross_check": None if cross is None else {"body_len": cross[0], "op_id_prefix": cross[1]},
            "note": note}

    # D1 signs under g1 here, with author P given by hand.
    d1 = Store("d1", lg, ["g1", "c0", "t0", "m1"], key["D1"], key_name)
    an3 = {"B": Bv(MAIN, [], b5_intent["AN3"]), "name": "empty", "message": ""}
    construct("CX1", ("anchor.create", an3), lambda t: build_anchor(lg, d1, r1, p, t[1]),
              [([], ["g1"], 222)], b5_name="AN3",
              note="AN3 rebuilt: base empty, so auth_deps = max_L({g1}) = {g1}, parents none, the Frontier empty")
    t0c = {"doc": oid["c0"], "B": Bv(MAIN, [oid["c0"]], b5_intent["t0"]), "merge": False,
           "input": ("splices", [(0, 0, "ab")])}
    construct("CX2", ("doc.edit", t0c),
              lambda t: build_doc_ops(lg, d1, r1, p, t[1], edit_payloads(lg, d1, t[1])),
              [([], ["c0"], 247)], b5_name="t0",
              note="t0 rebuilt as doc.edit(c0, base {c0}, [(0, 0, \"ab\")]): no doc op in the base, so parents "
                   "none; witnesses {g1, c0}; g1 is in c0's past, covered only by another witness")
    up = {"B": Bv(MAIN, [oid["t0"]], b5_intent["uP"]), "target_author": p, "target_intent": b5_intent["t0"]}
    construct("CX4", ("undo.intent", up), lambda t: build_undo(lg, d1, r1, p, t[1]),
              [(["t0"], [], 285)], b5_name="uP",
              note="uP rebuilt: Undo(P, t0) at base {t0}: parents {t0}; witnesses {g1, c0}, both in t0's past, "
                   "so auth_deps is empty")
    # uA: K/A/g2 on branch B, Undo(A, a1) at base {k1}. The base's doc heads on B are {k1} (t0 is in k1's
    # replay past); the witnesses g2 and c0 are both in k1's past, so auth_deps is empty; the target
    # intent differs from t0's, and the grant covers B through a proposals list.
    kstore = Store("k", lg, ["g1", "g2", "c0", "t0", "k1"], key["K"], key_name)
    check(kstore.bound_author() == actor("A"), "K binds A under g2")
    ua = {"B": Bv(BRANCH_B, [oid["k1"]], b5_intent["a2"]), "target_author": actor("A"),
          "target_intent": b5_intent["a1"]}
    construct("CX5", ("undo.intent", ua), lambda t: build_undo(lg, kstore, r1, actor("A"), t[1]),
              [(["k1"], [], 285)], b5_name="uA", who=("K", "A", "g2"),
              note="uA rebuilt: Undo(A, a1) on branch B at base {k1}: parents {k1}; witnesses {g2, c0}, both in "
                   "k1's past, so auth_deps is empty")
    ax = {"B": Bv(MAIN, [oid["t0"]], b5_intent["AN3"]), "name": "empty", "message": ""}
    construct("CX3", ("anchor.create", ax), lambda t: build_anchor(lg, d1, r1, p, t[1]),
              [([], ["t0"], 254)], cross=(254, "969f0929e377f383"),
              note="AN3's inputs at base {t0}: t0 covers g1 (t0 -> c0 -> g1), so max_L({g1, t0}) = {t0}; the "
                   "review computed 254 bytes and this OpId prefix")

    # ---- negative cases
    neg = out["negative"]

    def bad(name, group, raw, reason, expected, note, owner):
        try:
            decode_command(raw)
        except DecodeError as e:
            got = str(e)
        else:
            raise CheckFailed(name + " decodes")
        check(got == reason, "%s: the decoder says %r, the vector expects %r" % (name, got, reason))
        neg[name] = {"group": group, "request": raw.hex(), "request_len": len(raw), "decoder": reason,
                     "expected": expected, "note": note, "owner": owner}

    NE = "not encodable"
    OWN_DEC = "P5-1's strict decoder; P6 at the wire"
    al1 = bytes.fromhex(out["commands"]["AL1"]["request"])
    al2 = bytes.fromhex(out["commands"]["AL2"]["request"])
    head = len(command(r1, "branch.alias.put", p, b"")) + len(string("draft"))
    check(al2[head] == 1, "AL2's option tag")
    tag2 = bytearray(al2)
    tag2[head] = 2
    bad("N1", NE, bytes(tag2), "option tag", "decode error (row 1)", "AL2 with option tag 02", OWN_DEC)
    bad("N2", NE, al1 + b"\0", "trailing bytes", "decode error (row 1)", "AL1 with one trailing byte", OWN_DEC)
    t3 = bytes.fromhex(out["commands"]["T3"]["request"])
    bad("N3", NE, t3[:-1], "length overflow", "decode error (row 1)",
        "T3 one byte short: the name's length runs past the end", OWN_DEC)
    check(oid["c0"] > oid["t0"], "c0 sorts after t0")
    rev = MAIN + u32(2) + oid["c0"] + oid["t0"]
    bad("N4", NE, command(r1, "redo.ops", p, rev + intent(2009) + u32(0)), "set out of order or repeated",
        "decode error (row 1)", "a base set {c0, t0} written out of raw-byte order", OWN_DEC)
    rep = MAIN + u32(0) + intent(2009) + u32(2) + oid["t0"] + oid["t0"]
    bad("N5", NE, command(r1, "redo.ops", p, rep), "set out of order or repeated", "decode error (row 1)",
        "a redo.ops target set holding t0 twice", OWN_DEC)
    rd1 = {"B": Bv(MAIN, [oid["t0"]], intent(2009)), "targets": ()}
    v2 = command(r1, "redo.ops", p, encode_args("redo.ops", rd1), method_version=2)
    bad("N6", NE, v2, "method_version is not 1",
        "decode error (row 1): the catalog accepts method_version 1 only", "RD1 at method_version 2, as raw bytes",
        OWN_DEC)
    r1req = bytes.fromhex(out["commands"]["RD1"]["request"])
    check(digest(v2) != digest(r1req), "N6's digest is RD1's")
    neg["N6"]["digest"] = digest(v2).hex()
    neg["N6"]["note"] += "; its digest differs from RD1's"
    # N7: doc.edit text that is not UTF-8: ED A0 80 (U+D800's surrogate form), written as raw bytes.
    c8_req = bytes.fromhex(out["commands"]["C8"]["request"])
    check(c8_req.endswith(u32(1) + b"\0"), "C8 ends with its one-byte text")
    raw7 = c8_req[:-5] + u32(3) + b"\xed\xa0\x80"
    bad("N7", NE, raw7, "invalid UTF-8", "decode error (row 1)",
        "C8 with its text replaced by ED A0 80, a surrogate's bytes, which UTF-8 forbids",
        "P5-1's strict decoder; at the JSON layer a lone \"\\uD800\" is P6's JSON decoding, not tested here")

    def other(name, base_vec, method, author, typed, note):
        raw = command(r1, method, author, encode_args(method, typed))
        d = digest(raw).hex()
        check(d != out["commands"][base_vec]["digest"], name + ": same digest as " + base_vec)
        _, m_d, a_d, t_d = decode_command(raw)
        check(m_d == method and a_d == author and t_d == typed, name + " does not decode back")
        neg[name] = {"group": "legal bytes, other digest", "of": base_vec, "request": raw.hex(),
                     "request_len": len(raw), "digest": d, "note": note, "owner": "P5-0 (generator), P5-1"}

    other("D1", "UN1", "undo.intent", actor("E"), un1, "UN1 with author E")
    other("D2", "UN1", "undo.intent", p, dict(un1, B=Bv(MAIN, [oid["t0"]], intent(2013))), "UN1 with intent 2013")
    al1_t = {"name": "draft", "expected": None, "to": BRANCH_B, "intent": intent(2010)}
    other("D3", "AL1", "branch.alias.put", p, dict(al1_t, expected=MAIN), "AL1 with expected Some(MAIN) instead of None")
    other("D4", "T1", "doc.create", p, {"parent": ROOT, "B": tree_b, "name": "ne\u0301w.md"},
          "T1's name with e + U+0301 for e: kept as given, no normalization")

    def refused(name, method, typed, expected, note):
        req = command(r1, method, p, encode_args(method, typed))
        check(decode_command(req) == (r1, method, p, typed), name + " does not decode back")
        got = validate(method, typed)
        check(got == expected, "%s: the field validator answers %r, the vector expects %r" % (name, got, expected))
        neg[name] = {"group": "argument rejection before settlement", "method": method, "args": show_args(method, typed),
                     "request": req.hex(), "request_len": len(req), "digest": digest(req).hex(),
                     "expected": expected + ", unrecorded (row 1)", "note": note,
                     "owner": "P5-6 (the typed arguments); P6 (the wire)"}

    bt = Bv(MAIN, [oid["m1"]], intent(2003))
    ba = Bv(MAIN, [], intent(2007))
    bedit = Bv(MAIN, [oid["t0"]], intent(1000))
    INAME = "InvalidParams (InvalidName) on name"
    refused("X1", "tree.rename", {"node": ROOT, "B": bt, "name": "a/b"}, "InvalidParams (ReservedNode) on node",
            "both node and name fail; node comes first in parameter order")
    refused("X2", "tree.delete", {"node": TRASH, "B": bt}, "InvalidParams (ReservedNode) on node", "TRASH as node")
    refused("X3", "doc.create", {"parent": ROOT, "B": bt, "name": "a/b"}, INAME, "a slash")
    refused("X4", "dir.create", {"parent": ROOT, "B": bt, "name": ".."}, INAME, "\"..\"")
    refused("X5", "tree.rename", {"node": oid["c0"], "B": bt, "name": "x" * 256}, INAME, "a tree name of 256 bytes")
    refused("X6", "anchor.create", {"B": ba, "name": "", "message": ""}, INAME, "an empty anchor name")
    refused("X7", "anchor.create", {"B": ba, "name": "n", "message": "m" * 16385},
            "InvalidParams (MessageTooLong) on message", "a message of 16,385 bytes")
    refused("X8", "branch.alias.put", {"name": "main", "expected": None, "to": BRANCH_B, "intent": intent(2010)},
            "AliasReserved", "main as an alias name")
    refused("X9", "doc.edit", {"doc": oid["c0"], "B": bedit, "merge": False,
                               "input": ("splices", [(1, 0, "x"), (0, 0, "y")])},
            "SplicesOutOfOrder", "pos 1 then pos 0")
    refused("X10", "doc.create", {"parent": ROOT, "B": bt, "name": ""}, INAME, "an empty tree name")
    refused("X11", "dir.create", {"parent": ROOT, "B": bt, "name": "."}, INAME, "\".\"")
    refused("X12", "tree.rename", {"node": oid["c0"], "B": bt, "name": "a\0b"}, INAME, "U+0000 in a tree name")
    refused("X13", "anchor.create", {"B": ba, "name": "n" * 256, "message": ""}, INAME, "an anchor name of 256 bytes")
    refused("X14", "doc.create", {"parent": ROOT, "B": bt, "name": "\u00e9" * 128}, INAME,
            "\"é\" x 128: 256 bytes but 128 scalars; the bound counts bytes")
    refused("X16", "anchor.create", {"B": ba, "name": "\u00e9" * 128, "message": ""}, INAME,
            "an anchor name of \"\u00e9\" x 128: 256 bytes but 128 scalars")
    refused("X17", "anchor.create", {"B": ba, "name": "n", "message": "\u00e9" * 8193},
            "InvalidParams (MessageTooLong) on message", "a message of \"\u00e9\" x 8193: 16,386 bytes, 8,193 scalars")
    refused("X15", "doc.edit", {"doc": oid["c0"], "B": bedit, "merge": False,
                                "input": ("splices", [(0, 2, ""), (1, 0, "Y")])},
            "SplicesOutOfOrder", "starts increase (0, then 1) but the ranges overlap: 0 + 2 > 1")

    # The boundary values are legal: they decode and pass the validator.
    legal = [
        ("tree.rename", {"node": oid["c0"], "B": bt, "name": "x" * 255}),
        ("doc.create", {"parent": ROOT, "B": bt, "name": "\u00e9" * 127 + "x"}),
        ("anchor.create", {"B": ba, "name": "a\0b", "message": "m" * 16384}),
        ("anchor.create", {"B": ba, "name": "n" * 255, "message": ""}),
        ("anchor.create", {"B": ba, "name": "\u00e9" * 127 + "x", "message": "\u00e9" * 8192}),
        ("doc.edit", {"doc": oid["c0"], "B": bedit, "merge": False,
                      "input": ("splices", [(0, 1, ""), (1, 0, "Y"), (1, 0, "Z")])}),
    ]
    for method, typed in legal:
        _, _, _, t_d = decode_command(command(r1, method, p, encode_args(method, typed)))
        check(t_d == typed and validate(method, typed) is None, "a boundary value is refused: %s" % method)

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
    check(alias_fp({}) == hashlib.sha256(string("main") + MAIN).hexdigest(), "F1")
    check(alias_fp({"draft": BRANCH_B, "Zeta": BRANCH_C}) == hashlib.sha256(
        string("Zeta") + BRANCH_C + string("draft") + BRANCH_B + string("main") + MAIN).hexdigest(), "F2")

    # sensitivity: no two encodable vectors share a digest
    ds = [v["digest"] for v in out["commands"].values()] + [v["digest"] for v in neg.values() if "digest" in v]
    ds += [v["digest"] for v in out["reproduced"].values()]
    check(len(set(ds)) == len(ds), "two vectors share a digest")

    # ---- owner item 6
    doc6 = item6.document(item6.generate())

    texts = {OUT: json.dumps(out, indent=1, sort_keys=True, ensure_ascii=True) + "\n",
             item6.OUT: json.dumps(doc6, indent=1, sort_keys=True, ensure_ascii=True) + "\n"}
    if check_mode:
        bad_files = []
        for path, text in texts.items():
            with open(path, "rb") as f:
                if f.read() != text.encode("ascii"):
                    bad_files.append(os.path.basename(path))
        if bad_files:
            print("DIFFERS:", ", ".join(bad_files), file=sys.stderr)
            return 1
        print("vectors.json and vectors_item6.json reproduced byte for byte")
        return 0
    for path, text in texts.items():
        with open(path, "w", newline="\n") as f:
            f.write(text)
    print("wrote vectors.json (%d commands, %d construction checks, %d negative cases) and vectors_item6.json "
          "(%d cases, %d calibrations)" % (len(out["commands"]), len(out["construction_checks"]), len(neg),
                                          len(doc6["cases"]), len(doc6["calibration"])))
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (CheckFailed, DecodeError) as e:
        print("CHECK FAILED:", e, file=sys.stderr)
        sys.exit(1)
