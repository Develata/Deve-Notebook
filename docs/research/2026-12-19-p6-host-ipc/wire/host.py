"""A small model of the host: it derives the answer to every `host` example from the specs.

Standard library only. Written from B5 (§A, §B), the undo spec, S1 §3, S2 §1-§6 and the wire document.
It shares no code with gen.py and reads no example. It covers what the fixtures need, and raises
Unmodelled where it does not know, so a case outside it fails instead of passing unchecked:

- one branch (MAIN) with ops; a linear tree history; no two inserts that compete for one gap;
- commands under one unrevoked grant with every capability they need.
"""

import base64
import functools
import hashlib
from collections import OrderedDict

import wire
from wire import Bad, Fault, lp, u16, u32, u64

KIB256, MIB16, HEADS, OPS_PAGE, DETAIL_PAGE = 262144, 16777216, 524287, 1024, 65536
ROOT, TRASH = bytes(32), b"\xff" * 32
MAIN = bytes(16)
INSERT, DELETE, MOVE, UNDO, REVERT, ANCHOR, GRANT, REVOCATION = 1, 2, 3, 4, 5, 0x10, 0x11, 0x12
CAPS = {"TEXT": 1, "TREE": 2, "UNDO_OWN": 4, "UNDO_ANY": 8, "ANCHOR": 16}
CREATED, ALREADY, VISIBLE = 0x0002, 0x0001, 0x0003
TREE_COMMANDS = {"doc.create", "dir.create", "tree.rename", "tree.move", "tree.delete", "tree.restore"}
ALIAS_COMMANDS = {"branch.alias.put", "branch.alias.remove"}
COMMANDS = TREE_COMMANDS | ALIAS_COMMANDS | {"doc.edit", "anchor.create", "undo.intent", "redo.ops"}
WRITE_CALLS = COMMANDS | {"entry.submit", "write.begin", "write.finish"}
SETTLING_CALLS = COMMANDS | {"entry.submit", "write.finish"}
ACTOR_KINDS = {1: "person", 2: "agent", 3: "external_editor", 4: "plugin", 5: "peer"}
MAX_U32 = 2**32 - 1
ASSEMBLY_MS = 60000
BUDGETS = {"page_rows", "held_heads", "connections", "subscriptions", "assemblies_bytes", "snapshot_bytes",
           "window_min_bytes", "window_max_bytes", "window_total_bytes", "clock"}
CHARGE = {"stage": 1024, "head": 32, "part": 128, "run": 72, "node": 96, "text change": 104, "tree change": 152}
NO_LIMIT = 1 << 62

h = bytes.fromhex
sha = lambda b: hashlib.sha256(b).digest()
b64 = lambda b: base64.b64encode(b).decode()


class Unmodelled(Bad):
    """A case that this model does not decide."""


def model(ok, text):
    if not ok:
        raise Unmodelled("the model does not cover: " + text)


# ------------------------------------------------------------------ Ed25519, B5 §A.5
Q = 2 ** 255 - 19
L = 2 ** 252 + 27742317777372353535851937790883648493
D = -121665 * pow(121666, Q - 2, Q) % Q
BASE_Y = 4 * pow(5, Q - 2, Q) % Q


def root_of(x2, sign):
    x = pow(x2, (Q + 3) // 8, Q)
    if (x * x - x2) % Q:
        x = x * pow(2, (Q - 1) // 4, Q) % Q
    if (x * x - x2) % Q or (x == 0 and sign):
        return None
    return Q - x if x & 1 != sign else x


def point(b):
    """A canonical encoding to a point in extended coordinates, or None."""
    n = int.from_bytes(b, "little")
    y, sign = n & ((1 << 255) - 1), n >> 255
    if y >= Q:
        return None
    x = root_of((y * y - 1) * pow(D * y * y + 1, Q - 2, Q) % Q, sign)
    return None if x is None else (x, y, 1, x * y % Q)


def add(p, q):
    a, b = (p[1] - p[0]) * (q[1] - q[0]) % Q, (p[1] + p[0]) * (q[1] + q[0]) % Q
    c, d = 2 * p[3] * q[3] * D % Q, 2 * p[2] * q[2] % Q
    e, f, g, i = b - a, d - c, d + c, b + a
    return e * f % Q, g * i % Q, f * g % Q, e * i % Q


def times(n, p):
    out = (0, 1, 1, 0)
    while n:
        if n & 1:
            out = add(out, p)
        p, n = add(p, p), n >> 1
    return out


def encode_point(p):
    z = pow(p[2], Q - 2, Q)
    x, y = p[0] * z % Q, p[1] * z % Q
    return (y | (x & 1) << 255).to_bytes(32, "little")


def small(p):
    q = times(8, p)
    return q[0] % Q == 0 and (q[1] - q[2]) % Q == 0


@functools.lru_cache(None)
def verify(key, message, signature):
    a, r, s = point(key), point(signature[:32]), int.from_bytes(signature[32:], "little")
    if a is None or r is None or small(a) or small(r) or s >= L:
        return False
    k = int.from_bytes(hashlib.sha512(signature[:32] + key + message).digest(), "little") % L
    base = (root_of((BASE_Y ** 2 - 1) * pow(D * BASE_Y ** 2 + 1, Q - 2, Q) % Q, 0), BASE_Y)
    base = (base[0], base[1], 1, base[0] * base[1] % Q)
    minus = (Q - a[0], a[1], 1, Q - a[3])
    return encode_point(add(times(s, base), times(k, minus))) == signature[:32]


# ------------------------------------------------------------------ B5's bodies
class Op:
    """A decoded op. `target` is None for the repository, "tree", or a document's ID."""

    __slots__ = ("id", "repo", "target", "branch", "signer", "author", "grant", "intent", "parents", "auth_deps", "kind",
                 "data", "height", "past", "replay")


class Body:
    def __init__(self, b):
        self.b, self.i = b, 0

    def take(self, n):
        wire.need(self.i + n <= len(self.b), "a fixture's body is cut")
        self.i += n
        return self.b[self.i - n:self.i]

    def num(self, n):
        return int.from_bytes(self.take(n), "big")

    def string(self):
        return self.take(self.num(4)).decode("utf-8")

    def set(self):
        return tuple(self.take(32) for _ in range(self.num(4)))

    def option(self, n):
        return self.take(n) if self.num(1) else None


@functools.lru_cache(None)
def parse_body(body):
    r, o = Body(body), Op()
    wire.need(r.num(2) == 1, "a fixture's rules version")
    o.id = sha(wire.OP_ID + body)
    o.repo = r.take(32)
    tag = r.num(1)
    o.target = (None, "tree")[tag] if tag < 2 else r.take(32)
    o.branch, o.signer, o.author, o.grant = r.take(16), r.take(32), r.take(32), r.option(32)
    o.intent, o.parents, o.auth_deps, o.kind = r.take(16), r.set(), r.set(), r.num(1)
    k = o.kind
    if k == INSERT:
        o.data = {"pos": r.num(4), "text": r.string()}
    elif k == DELETE:
        o.data = {"pos": r.num(4), "len": r.num(4)}
    elif k == MOVE:
        new = r.num(1) == 0
        o.data = {"new": {1: "dir", 2: "doc"}[r.num(1)] if new else None, "node": o.id if new else r.take(32),
                  "parent": r.take(32), "name": r.string()}
    elif k == UNDO:
        o.data = {"author": r.take(32), "intent": r.take(16)}
    elif k == REVERT:
        o.data = {"targets": r.set()}
    elif k == ANCHOR:
        o.data = {"name": r.string(), "message": r.string(), "frontier": r.set()}
    elif k == GRANT:
        d = o.data = {"grantee": r.take(32)}
        d["authors"] = [(r.take(32), r.num(1), r.string()) for _ in range(r.num(4))]
        d["main"] = r.num(1) == 1
        d["proposals"] = {0: lambda: "none", 1: lambda: "any",
                          2: lambda: {"list": [r.take(16).hex() for _ in range(r.num(4))]}}[r.num(1)]()
        d["caps"], d["lease"], d["enrolment"], d["label"] = r.num(2), r.num(8), r.option(32), r.string()
    elif k == REVOCATION:
        o.data = {"grant": r.take(32), "reason": r.num(1)}
    else:
        raise Bad("a fixture's payload kind %d" % k)
    wire.need(r.i == len(body), "a fixture's body has a trailer")
    return o


def string(s):
    return lp(s.encode())


def set32(ids):
    return u32(len(ids)) + b"".join(sorted(ids))


# ------------------------------------------------------------------ the ledger
class Ledger:
    """The admitted ops in their order, in commits, and what a version shows."""

    def __init__(self):
        self.ops, self.commits, self.cache = OrderedDict(), [], {}

    def admit(self, bodies):
        """One commit. Every dependency is there already."""
        for body in bodies:
            o = parse_body(body)
            deps = o.parents + o.auth_deps
            wire.need(all(d in self.ops for d in deps) and o.id not in self.ops, "an op admitted too early, or twice")
            o.height = 1 + max(self.ops[d].height for d in deps) if deps else 0
            o.past = frozenset(deps).union(*(self.ops[d].past for d in deps))
            own = [self.ops[d] for d in o.parents]
            o.replay = frozenset(o.parents).union(*(p.replay for p in own))
            self.ops[o.id] = o
        self.commits.append([parse_body(b).id for b in bodies])
        self.cache = {}

    def order(self, ids):
        return sorted(ids, key=lambda i: (self.ops[i].height, i))

    def closure(self, ids):
        return frozenset(ids).union(*(self.ops[i].past for i in ids))

    def maximal(self, ids):
        """heads_L: the elements that no other has in its ledger past."""
        covered = frozenset().union(*(self.ops[i].past for i in ids))
        return sorted(i for i in ids if i not in covered)

    def visible(self, i, branch):
        o = self.ops[i]
        return o.target is not None and o.branch in (branch, MAIN)

    def dag(self, version, target, branch=MAIN):
        return frozenset(i for i in version if self.ops[i].target == target and self.visible(i, branch))

    def dag_heads(self, version, target, branch=MAIN):
        """A DAG's heads along its own parents."""
        ids = self.dag(version, target, branch)
        covered = frozenset().union(*(self.ops[i].replay for i in ids))
        return [i for i in ids if i not in covered]

    def scope_heads(self, version, docs, branch=MAIN):
        """heads_L(D ∪ T), for these documents."""
        ids = self.dag_heads(version, "tree", branch)
        for d in docs:
            ids += self.dag_heads(version, d, branch)
        return self.maximal(ids)

    def documents(self, version, branch=MAIN):
        return {self.ops[i].target for i in version if self.visible(i, branch) and self.ops[i].target != "tree"}

    def governance(self, version):
        return self.maximal([i for i in version if self.ops[i].kind in (GRANT, REVOCATION)])

    # -------------------------------------------------------------- undo
    def in_force(self, dag):
        """The ops of a DAG that no control op in force covers."""
        undone, reverted = set(), set()
        for i in reversed(self.order(dag)):  # a control op's cover comes from later ones only
            o = self.ops[i]
            if i in reverted or o.kind not in (UNDO, REVERT):
                continue
            if o.kind == REVERT:
                reverted |= set(o.data["targets"])
            else:
                undone |= {p for p in o.replay & dag if self.ops[p].kind in (INSERT, DELETE, MOVE)
                           and (self.ops[p].author, self.ops[p].intent) == (o.data["author"], o.data["intent"])}
        return {i for i in dag if i not in undone and i not in reverted}

    # -------------------------------------------------------------- text
    def chars(self, dag):
        """The document's characters in order, deleted ones included: [(op, offset)], and the visible set."""
        key = ("chars", dag)
        if key in self.cache:
            return self.cache[key]
        force, row, gone = self.in_force(dag), [], set()
        for i in self.order(dag):
            o = self.ops[i]
            if o.kind not in (INSERT, DELETE):
                continue
            before = self.text(o.replay)
            pos = o.data["pos"]
            if o.kind == DELETE:
                wire.need(pos + o.data["len"] <= len(before), "a fixture deletes out of range")
                gone |= set(before[pos:pos + o.data["len"]]) if i in force else set()
                continue
            wire.need(pos <= len(before), "a fixture inserts out of range")
            at = row.index(before[pos - 1]) + 1 if pos else 0
            end = row.index(before[pos]) if pos < len(before) else len(row)
            model(at == end, "two inserts in one gap")
            row[at:at] = [(i, n) for n in range(len(o.data["text"]))]
        self.cache[key] = row, [c for c in row if c not in gone and c[0] in force]
        return self.cache[key]

    def text(self, dag):
        return self.chars(frozenset(dag))[1]

    def scalar(self, c):
        return self.ops[c[0]].data["text"][c[1]]

    def runs(self, chars):
        """Consecutive characters of one op."""
        out = []
        for op, n in chars:
            if out and out[-1]["op"] == op.hex() and out[-1]["offset"] + out[-1]["len"] == n:
                out[-1]["len"] += 1
            else:
                out.append({"op": op.hex(), "offset": n, "len": 1, "author": self.ops[op].author.hex()})
        return out

    def text_changes(self, before, after):
        """From one set of a document's ops to the same with one more, as changes applied one after another."""
        row, now = self.chars(after)
        old, now, out, pos = set(self.text(before)), set(now), [], 0
        for c in row:
            if c in now and c in old:
                pos += 1
            elif c in old:
                if out and "delete" in out[-1] and out[-1]["delete"]["pos"] == pos:
                    out[-1]["delete"]["len"] += 1
                else:
                    out.append({"delete": {"pos": pos, "len": 1}})
            elif c in now:
                last = out[-1].get("insert") if out else None
                if last and last["op"] == c[0].hex() and last["offset"] + last["len"] == c[1] and last["pos"] + last["len"] == pos:
                    last["len"] += 1
                    last["text"] += self.scalar(c)
                else:
                    out.append({"insert": {"pos": pos, "op": c[0].hex(), "offset": c[1], "len": 1,
                                           "author": self.ops[c[0]].author.hex(), "text": self.scalar(c)}})
                pos += 1
        return out

    # -------------------------------------------------------------- the tree
    def tree(self, dag):
        """{node: (kind, (parent, name) or None)}"""
        key = ("tree", dag)
        if key in self.cache:
            return self.cache[key]
        out, force, last = {}, self.in_force(dag), None
        for i in self.order(dag):
            o = self.ops[i]
            model(last is None or last in o.replay, "a concurrent tree history")
            last = i
            if o.kind != MOVE:
                continue
            d = o.data
            kind = d["new"] or out[d["node"]][0]
            if i in force:
                model(d["new"] or out[d["node"]][1], "a move of an unplaced node")
                out[d["node"]] = kind, (d["parent"], d["name"])
            elif d["new"]:
                out[d["node"]] = kind, None
        self.cache[key] = out
        return out


def broken_at(tree, node):
    """The node that breaks a node's path to ROOT: trashed or unplaced. None: it is placed."""
    while node != ROOT:
        place = tree[node][1]
        if place is None or place[0] == TRASH:
            return node
        node = place[0]
    return None


def below(tree, node):
    """The current descendants of a node."""
    out = {node}
    while True:
        more = {n for n, (_, p) in tree.items() if p and p[0] in out} - out
        if not more:
            return out - {node}
        out |= more


# ------------------------------------------------------------------ records
class Rejected(Exception):
    """A command refused before signing: a recorded code, with its detail."""

    def __init__(self, code, detail=b""):
        super().__init__(code)
        self.code, self.detail = code, detail


def receipt_fingerprint(r, form):
    """S2 §1.5's fingerprint, from a receipt that has all its ops and its detail."""
    head = b"\x01" + h(r["digest"]) + bytes([form, 1 if r["state"] == "committed" else 2])
    if r["state"] == "committed":
        body = u64(int(r["op_count"]))
    else:
        j = r["state"]["rejected"]
        f = j.get("failing")
        body = string(j["code"]) + (b"\0" if f is None else b"\x01" + u32(f["index"]) + (
            b"\x01" + h(f["op"]) if "op" in f else b"\0"))
    ops = b"".join(h(e["op"]) + bytes([e["new"]]) for e in r["ops"])
    return hashlib.sha256(wire.RECEIPT + head + body + u16(r["detail_tag"]) + u64(int(r["detail_bytes"])) + ops
                          + base64.b64decode(r["detail"])).hexdigest()


def receipt(p, codes, form, ops=(), tag=0, detail=b"", code=None, failing=None):
    """A whole receipt: every op, and the detail whatever its length."""
    state = "committed"
    if code:
        state = {"rejected": {"code": code}}
        wire.need(codes.get(code) is not None, "%s is no recorded code" % code)
        tag = codes[code]
        if failing:
            state["rejected"]["failing"] = dict({"index": failing[0]}, **({"op": failing[1].hex()} if failing[1] else {}))
    r = {"repo": p["repo"], "creating_key": p["creating_key"], "request_id": p["request_id"], "digest": p["digest"],
         "state": state, "op_count": str(len(ops)), "detail_tag": tag, "detail_bytes": str(len(detail)), "fingerprint": "",
         "ops": [{"op": o.hex(), "new": new} for o, new in ops], "detail": b64(detail)}
    r["fingerprint"] = receipt_fingerprint(r, form)
    return r


def summary(r):
    """The receipt as it goes on the wire: the first page of ops, and the detail when it is small."""
    out = dict(r, ops=r["ops"][:OPS_PAGE])
    if int(r["detail_bytes"]) > DETAIL_PAGE:
        del out["detail"]
    return out


def tree_detail(nodes, before, now):
    """S1's tag 0x0012: each node with its position in B and in C. S1's `Seq` counts in a `u64`."""
    def position(tree, n):
        place = tree.get(n, (None, None))[1]
        return b"\0" if place is None else b"\x01" + place[0] + string(place[1])
    nodes = sorted(set(nodes))
    return u64(len(nodes)) + b"".join(n + position(before, n) + position(now, n) for n in nodes)


# ------------------------------------------------------------------ tokens
def token(kind, fields):
    raw = bytes([1, kind]) + fields
    return b64(raw + sha(wire.TOKEN + raw)[:16])


def open_token(text, kind):
    """A token's fields, or None when it is damaged or of another kind."""
    raw = base64.b64decode(text)
    if len(raw) < 18 or raw[:2] != bytes([1, kind]) or sha(wire.TOKEN + raw[:-16])[:16] != raw[-16:]:
        return None
    return raw[2:-16]


def fingerprint(heads):
    return sha(set32(heads))


def path_name(s):
    return 1 <= len(s.encode()) <= 255 and "/" not in s and "\0" not in s and s not in (".", "..")


def fields_of(row):
    """The sliced fields in token order, as (container, key)."""
    fields = [(row, "parents"), (row, "auth_deps")]
    (kind, payload), = row["payload"].items()
    if kind in ("insert", "revert"):
        fields.append((payload, "text" if kind == "insert" else "targets"))
    if kind == "grant":
        fields.append((payload, "authors"))
        if isinstance(payload["proposals"], dict):
            fields.append((payload["proposals"], "list"))
    return fields


class Subscription:
    def __init__(self, scope, window, start):
        self.scope, self.window, self.n = scope, window, start
        self.sent, self.consumed, self.ended = 0, 0, False
        self.queue, self.lengths = [], {}
        self.installed = {0: start} if start is not None else {}  # message: the commit it installs
        self.snapshot = start is None


# ------------------------------------------------------------------ the host
class Host:
    def __init__(self, schema, codes, fixture, store, bodies, keys, limits):
        self.schema, self.codes, self.fixture = schema, codes, fixture
        self.keys, self.host_key = keys, keys[store["host_key"]]
        self.instance = base64.b64decode(fixture["instance"])
        self.generation = base64.b64decode(fixture["generation"])
        wire.need(set(limits) <= BUDGETS, "unknown budget")
        for k, v in limits.items():
            wire.need(v is None if k == "clock" else type(v) is int and 0 <= v <= MAX_U32 and (v or k != "page_rows"),
                      "invalid budget: " + k)
        self.connection, self.now_ms = -1, 0
        self.limits = {"assemblies_bytes": 4 * MIB16, "snapshot_bytes": int(fixture["snapshot_bytes"]),
                       "window_min_bytes": wire.MESSAGE_LIMIT, **limits}
        self.frames = {bodies[n] for n in ("g1", "g4", "c0", "m1", "t0")}
        self.clock = "clock" not in limits or limits["clock"] is not None
        self.ledger = Ledger()
        for name in store["admitted"]:
            self.ledger.admit([bodies[name]])
        self.repo = parse_body(bodies["g1"]).repo
        self.records, self.claims, self.judgments, self.rejected_seen = {}, {}, {}, {}
        self.forms = {}  # a request's form, which its receipt's fingerprint covers
        self.aliases = {"main": MAIN}
        self.held, self.refs = OrderedDict(), 0
        self.connect()

    def connect(self):
        """A new connection. What belongs to the old one goes with it."""
        self.connection += 1
        first = int.from_bytes(base64.b64decode(self.fixture["challenge"]), "big")
        self.challenge = (first + self.connection).to_bytes(32, "big")
        self.key, self.author = self.host_key, None
        self.bind_sent = self.wrote = False
        self.upload, self.uploads = None, 0
        self.subs, self.pushes, self.numbers = [], [], 0

    def window_min(self):
        return self.limits["window_min_bytes"]

    def marked(self, method):
        """Step 9."""
        self.bind_before, self.wrote_before = self.bind_sent, self.wrote
        self.bind_sent |= method == "session.bind"
        self.wrote |= method in WRITE_CALLS

    def grants(self, key):
        """The key's admitted grants that nothing revokes."""
        ops = self.ledger.ops.values()
        revoked = {o.data["grant"] for o in ops if o.kind == REVOCATION}
        return [o for o in ops if o.kind == GRANT and o.data["grantee"] == key and o.id not in revoked]

    def bound_author(self):
        """The only actor that a grant names as anything but an external editor (D121)."""
        entries = [(a, ACTOR_KINDS[k]) for g in self.grants(h(self.host_key)) for a, k, _ in g.data["authors"]]
        others = {a for a, k in entries if k != "external_editor"}
        return others.pop().hex() if len(others) == 1 else None

    def call(self, method, p):
        """Step 11. Returns the result or raises Fault; `self.pushes` then has what goes out."""
        self.pushes = []
        name = method.replace(".", "_")
        if method in COMMANDS or method == "entry.submit":
            return self.settle(method, p)
        if method in READS:
            return getattr(self, name)(p)
        wire.need(hasattr(self, name), "no model of %s" % method)
        return getattr(self, name)(p)

    # -------------------------------------------------------------- the session
    def hello(self, p):
        if p["required_capabilities"]:
            raise Fault(None, None, "IncompatibleClient", {"reason": {"capability": {"index": 0}}})
        if "descriptor" in p:
            d = p["descriptor"]
            wire.need(hashlib.sha256(b"deve-notebook.repo-id\0" + h(d["root_key"]) + h(d["nonce"])).digest() == self.repo,
                      "a descriptor of another repository")
        self.author = self.bound_author()
        out = {"version": 1, "capabilities": [], "repo": self.repo.hex(), "instance": self.fixture["instance"],
               "host_key": self.host_key, "author": self.author, "challenge": b64(self.challenge),
               "limits": {"message_bytes": wire.MESSAGE_LIMIT, "request_bytes": MIB16, "part_bytes": KIB256, "parts": 64,
                          "assemblies_bytes": str(self.limits["assemblies_bytes"]), "assembly_ms": ASSEMBLY_MS,
                          "snapshot_bytes": str(self.limits["snapshot_bytes"]), "window_min_bytes": self.window_min(),
                          "read_deadline_ms": self.fixture["read_deadline_ms"]}}
        return {k: v for k, v in out.items() if v is not None}

    def session_bind(self, p):
        refuse = lambda reason: Fault(None, None, "BindNotAllowed", {"reason": reason})
        if self.bind_before:
            raise refuse("AlreadySent")
        if self.wrote_before:
            raise refuse("AfterWrite")
        if p["key"] == self.keys["R"]:
            raise refuse("RootKey")
        message = wire.SESSION + u16(1) + b"\x01" + self.repo + self.challenge + h(p["key"])
        if not verify(h(p["key"]), message, base64.b64decode(p["signature"])):
            raise Fault(None, None, "BadSessionProof", {})
        self.key = p["key"]
        if self.key != self.host_key:
            self.author = None
        return dict({"key": self.key}, **({"author": self.author} if self.author else {}))

    def repo_status(self, p):
        return {"repo": self.repo.hex(), "instance": self.fixture["instance"],
                "state": "initialized" if self.ledger.ops else "uninitialized", "readable_versions": [1]}

    # -------------------------------------------------------------- versions
    def fitting(self, sets):
        """Check width before the u32 count is encoded. A repeated set costs once."""
        budget = self.limits.get("held_heads", NO_LIMIT)
        if any(len(s) > min(MAX_U32, budget) for s in sets):
            return None
        prints = [fingerprint(s) for s in sets]
        return prints if sum(len(s) for s in dict(zip(prints, sets)).values()) <= budget else None

    def hold(self, sets):
        """The refs of these sets, held together. None: they do not fit."""
        prints = self.fitting(sets)
        if prints is None:
            return None
        budget = self.limits.get("held_heads", NO_LIMIT)
        for f, s in zip(prints, sets):
            if f not in self.held:
                self.refs += 1
                self.held[f] = sha(b"a ref of the model" + u32(self.refs))[:16].hex(), sorted(s)
            self.held.move_to_end(f)
        while sum(len(s) for _, s in self.held.values()) > budget:
            self.held.popitem(last=False)
        return [self.held[f][0] for f in prints]

    def lookup(self, ref):
        for fp, (name, heads) in self.held.items():
            if name == ref:
                self.held.move_to_end(fp)
                return heads
        raise Fault(None, None, "FrontierRefExpired", {})

    def wire_version(self, heads, ref):
        v = {"count": len(heads), "fingerprint": fingerprint(heads).hex(), "frontier_ref": ref}
        if len(heads) <= 64:
            v["heads"] = [x.hex() for x in sorted(heads)]
        return v

    def versions(self, *sets):
        refs = self.hold(sets)
        if refs is None:
            raise Fault(None, None, "ResourceExhausted:Versions", {})
        return [self.wire_version(s, r) for s, r in zip(sets, refs)]

    # -------------------------------------------------------------- settlement, S2 §1.5
    def settle(self, method, p):
        refuse = lambda code, detail=None: Fault(None, None, code, detail or {})
        if p["creating_key"] != self.key:
            raise refuse("CreatingKeyMismatch", {"session_key": self.key})
        return self.settle_bytes(method, p, wire.request_digest(wire.request_bytes(method, p)))

    def settle_bytes(self, method, p, computed):
        """From row 3 on."""
        refuse = lambda code, detail=None: Fault(None, None, code, detail or {})
        if computed != p["digest"]:
            raise refuse("DigestMismatch", {"computed": computed})
        if h(p["repo"]) != self.repo:
            raise refuse("RepositoryMismatch", {"repo": self.repo.hex()})
        key = p["creating_key"], p["request_id"]
        known = self.records.get(key) or self.claims.get(key)
        if known and known["digest"] != p["digest"]:
            raise refuse("RequestConflict")
        if key in self.records:
            return self.answer(method, p, self.records[key])
        entry = method == "entry.submit"
        self.forms[key] = 2 if entry else 1
        genesis = [self.genesis(base64.b64decode(f)) for f in p["frames"]] if entry else []
        if not self.ledger.ops and not (genesis and all(genesis)):
            raise refuse("NotInitialized")
        if self.ledger.ops and any(genesis):
            raise refuse("InitLedgerNotEmpty")
        if entry:
            return self.entry(p, key)
        if self.key != self.host_key:
            raise refuse("CommandNeedsHostSession")
        if self.author is None or p["author"] != self.author:
            raise refuse("AuthorNotBound")
        try:
            bodies, tag, detail = self.command(method, p)
            fresh, ops = {}, []
            for body in bodies:
                i = parse_body(body).id
                new = i not in self.ledger.ops and i not in fresh
                ops.append((i, new))
                if new:
                    fresh[i] = body
            if fresh:
                self.commit(list(fresh.values()))
            r = receipt(p, self.codes, 1, ops, tag, detail)
        except Rejected as x:
            r = receipt(p, self.codes, 1, detail=x.detail, code=x.code)
        self.records[key] = r
        return self.answer(method, p, r)

    def answer(self, method, p, r):
        out = {"outcome": {"receipt": summary(r)}}
        if r["state"] == "committed" and method in COMMANDS - ALIAS_COMMANDS:
            base = [h(x) for x in p["base"]]
            ops = [h(e["op"]) for e in r["ops"]]
            if method != "anchor.create":
                base = self.ledger.maximal(set(base) | set(ops))
            refs = self.hold([base])
            out["next_base"] = {"version": self.wire_version(base, refs[0])} if refs else {
                "unavailable": {"count": str(len(base))}}
        return out

    # -------------------------------------------------------------- commands, S2 §2
    def sign_under(self, p, cap, branch=MAIN):
        """The one grant that covers the command."""
        found = [g for g in self.grants(h(self.host_key)) if h(p["author"]) in [a for a, _, _ in g.data["authors"]]
                 and (g.data["main"] if branch == MAIN else g.data["proposals"] == "any") and g.data["caps"] & cap == cap
                 and not g.data["lease"]]
        model(len(found) == 1, "a command with %d grants" % len(found))
        return found[0].id

    def build(self, p, grant, target, parents, payload, witnesses=(), auth=None):
        """An op's body: its auth_deps are the witnesses that its parents do not bring (S2 §2.6)."""
        led = self.ledger
        if auth is None:
            auth = led.maximal({grant, *witnesses} - led.closure(parents))
        tag = b"\0" if target is None else b"\x01" if target == "tree" else b"\x02" + target
        return (u16(1) + self.repo + tag + h(p["branch"]) + h(self.host_key) + h(p["author"]) + b"\x01" + grant
                + h(p["intent"]) + set32(parents) + set32(auth) + payload)

    def command(self, method, p):
        """The bodies to admit, the detail's tag and the detail."""
        if method in ALIAS_COMMANDS:
            return self.alias(method, p)
        led = self.ledger
        model(h(p["branch"]) == MAIN, "a command on a proposal branch")
        base = [h(x) for x in p["base"]]
        if any(x not in led.ops or not (led.visible(x, MAIN) or method == "anchor.create") for x in base):
            raise Rejected("UnknownBase")
        before, now = led.closure(base), frozenset(led.ops)
        if method == "anchor.create":
            grant = self.sign_under(p, CAPS["ANCHOR"])
            payload = bytes([ANCHOR]) + string(p["name"]) + string(p["message"]) + set32(base)
            return [self.build(p, grant, None, [], payload, auth=led.maximal({grant, *base}))], 0, b""
        if method in TREE_COMMANDS:
            return self.tree_command(method, p, led.tree(led.dag(before, "tree")), led.tree(led.dag(now, "tree")))
        if method == "doc.edit":
            return self.edit(p, before, now)
        return self.control(method, p, before, now)

    def tree_command(self, method, p, old, new):
        led = self.ledger
        fail = lambda code, *nodes: Rejected(code, tree_detail(nodes, old, new))
        given = [h(p[k]) for k in ("node", "parent", "dst") if k in p]
        for n in given:
            if n not in (ROOT, TRASH) and n not in old:
                raise fail("NodeNotInBase", n)
        grant = self.sign_under(p, CAPS["TREE"])
        heads = led.dag_heads(frozenset(led.ops), "tree")
        op = lambda child, parent, name: [self.build(p, grant, "tree", heads, bytes([MOVE]) + child + parent + string(name))]

        def directory(d, role):
            if d == ROOT:
                return
            model(d != TRASH, "%s as a destination" % "TRASH")
            at = broken_at(new, d)
            if at:
                raise fail("NodeNotPlaced:" + role, d, at)
            if new[d][0] != "dir":
                raise fail("NotADirectoryTarget:" + role, d)

        def free(d, name, node=None):
            holders = [n for n, (_, place) in new.items() if place == (d, name) and n != node]
            if holders:
                raise fail("NameExists", *holders, *([node] if node else []))

        if method in ("doc.create", "dir.create"):
            parent = h(p["parent"])
            directory(parent, "parent")
            free(parent, p["name"])
            body = op(b"\0" + bytes([1 if method == "dir.create" else 2]), parent, p["name"])
            return body, CREATED, parse_body(body[0]).id
        node = h(p["node"])
        place, was = new[node][1], old[node][1]
        child = b"\x01" + node
        if method == "tree.restore":
            dst = h(p["dst"])
            if was is None or was[0] != TRASH:
                raise fail("NotTrashedInBase", node)
            if place is None or place[0] != TRASH:
                if place and place[0] == dst:
                    return [], ALREADY, b""
                raise fail("NodeChanged:parent", node)
            directory(dst, "dst")
            free(dst, place[1], node)
            return op(child, dst, place[1]), 0, b""
        if method == "tree.delete":
            at = broken_at(new, node)
            if at and new[at][1] is not None:
                return [], ALREADY, b""
            model(place is not None, "deleting an unplaced node")
            for i, field in enumerate(("parent", "name")):
                if was is None or place[i] != was[i]:
                    raise fail("NodeChanged:" + field, node)
            gained = below(new, node) - below(old, node)
            if gained:
                raise fail("DescendantsChanged", node, *gained)
            return op(child, TRASH, place[1]), 0, b""
        at = broken_at(new, node)
        if at:
            raise fail("NodeNotPlaced:node", node, at)
        if method == "tree.rename":
            if place[1] == p["name"]:
                return [], ALREADY, b""
            if was is None or was[1] != place[1]:
                raise fail("NodeChanged:name", node)
            free(place[0], p["name"], node)
            return op(child, place[0], p["name"]), 0, b""
        dst = h(p["dst"])
        directory(dst, "dst")
        if place[0] == dst:
            return [], ALREADY, b""
        if was is None or was[0] != place[0]:
            raise fail("NodeChanged:parent", node)
        if dst == node or dst in below(new, node):
            raise fail("WouldCreateCycle", node, dst)
        free(dst, place[1], node)
        return op(child, dst, place[1]), 0, b""

    def edit(self, p, before, now):
        led, doc = self.ledger, h(p["doc"])
        if doc not in led.dag(before, "tree") or led.ops[doc].data["new"] != "doc":
            raise Rejected("NodeNotInBase", tree_detail([doc], led.tree(led.dag(before, "tree")), led.tree(led.dag(now, "tree"))))
        model(broken_at(led.tree(led.dag(now, "tree")), doc) is None and not p["merge"], "an edit of a trashed document, or --merge")
        grant = self.sign_under(p, CAPS["TEXT"])
        old, cur = led.text(led.dag(before, doc)), led.text(led.dag(now, doc))
        heads, bodies = led.dag_heads(before, doc), []
        model(len(p["input"]["splices"]) == 1, "an edit of several splices")
        s = p["input"]["splices"][0]
        pos, end = s["pos"], s["pos"] + s["len"]
        model(end <= len(old) and (s["len"] or s["text"]), "an edit out of range, or empty")

        def clean(gap):
            """The neighbours of a gap of B are visible and adjacent in C."""
            left = cur.index(old[gap - 1]) if gap and old[gap - 1] in cur else -1 if not gap else None
            right = cur.index(old[gap]) if gap < len(old) and old[gap] in cur else len(cur) if gap == len(old) else None
            return None not in (left, right) and left + 1 == right

        run = old[pos:end]
        model(not run or (run[0] in cur and cur[cur.index(run[0]):][:len(run)] == run), "a conflicting delete")
        gap = pos if not run or clean(pos) else end
        gap = pos + 1 if len(run) > 1 else gap
        model(not s["text"] or clean(gap), "a conflicting insert")
        if run:
            bodies.append(self.build(p, grant, doc, heads, bytes([DELETE]) + u32(pos) + u32(len(run)), [doc]))
        if s["text"]:
            bodies.append(self.build(p, grant, doc, heads, bytes([INSERT]) + u32(gap) + string(s["text"]), [doc]))
        return bodies, 0, b""

    def control(self, method, p, before, now):
        led = self.ledger
        if method == "undo.intent":
            who = h(p["target_author"]), h(p["target_intent"])
            match = {i for i in before if led.visible(i, MAIN) and led.ops[i].kind in (INSERT, DELETE, MOVE)
                     and (led.ops[i].author, led.ops[i].intent) == who}
            if not match:
                raise Rejected("EmptyUndo")
            cap, payload = CAPS["UNDO_OWN"], bytes([UNDO]) + who[0] + who[1]
            model(p["target_author"] == p["author"], "undoing another's intent")
        else:
            match = {h(x) for x in p["targets"]}
            if not match or any(i not in before or led.ops[i].kind != UNDO for i in match):
                raise Rejected("InvalidRevert")
            cap, payload = CAPS["UNDO_OWN"], bytes([REVERT]) + set32(match)
        dags = {led.ops[i].target for i in match}
        model(len(dags) == 1, "a control op on several DAGs")
        target, = dags
        model(target == "tree" or broken_at(led.tree(led.dag(now, "tree")), target) is None, "an undo in the trash")
        grant = self.sign_under(p, cap)
        body = self.build(p, grant, target, led.dag_heads(before, target), payload, [] if target == "tree" else [target])
        show = (lambda l, d: l.tree(d)) if target == "tree" else (lambda l, d: l.text(d))
        old = show(led, led.dag(now, target))
        changed = False
        if parse_body(body).id not in led.ops:
            led.admit([body])
            changed = show(led, led.dag(frozenset(led.ops), target)) != old
            led.ops.popitem()
            led.commits.pop()
            led.cache = {}
        dag = b"\x01" + bytes(32) if target == "tree" else b"\x02" + target
        return [body], VISIBLE, u64(1) + dag + bytes([changed])

    def alias(self, method, p):
        """S2 §6.3: compare and set."""
        now = self.aliases.get(p["name"])
        if (now.hex() if now else None) != p.get("expected"):
            raise Rejected("AliasChanged")
        for b in ([now] if now else []) + ([h(p["to"])] if "to" in p else []):
            self.sign_under(p, 0, b)
        if method == "branch.alias.put":
            self.aliases[p["name"]] = h(p["to"])
        else:
            del self.aliases[p["name"]]
        return [], 0, b""

    # -------------------------------------------------------------- signed entries
    @staticmethod
    def frame(raw):
        """B5 stage 1: (body, signature), or None."""
        n = int.from_bytes(raw[:4], "big")
        return (raw[4:4 + n], raw[4 + n:]) if len(raw) == n + 68 and n >= 2 else None

    def genesis(self, raw):
        f = self.frame(raw)
        if f is None:
            return False
        model(f[0] in self.frames, "a signed frame outside the admitted fixture bodies")
        o = parse_body(f[0])
        return o.kind == GRANT and o.signer.hex() == self.keys["R"] and not o.parents and not o.auth_deps

    def entry(self, p, key):
        """S2 §1.5, rows 6, 7 and 9. The ops are B5's own, whose authorization is not judged again here."""
        led, seen, frames, fresh, ops = self.ledger, set(), [], {}, []
        mine = self.rejected_seen.setdefault(key[0], set())
        listed = {i for (k, _), c in self.claims.items() if k == key[0] for i in c["ops"]}
        for f in map(self.frame, map(base64.b64decode, p["frames"])):
            if f is None:
                frames.append((None, "Malformed{framing}"))
                continue
            body, sig = f
            o = parse_body(body)
            seen.add(o.id)
            if not verify(o.signer, wire.OP_SIG + body, sig):
                frames.append((o, "BadSignature"))
                continue
            frames.append((o, None))
            new = o.id not in led.ops and o.id not in fresh
            ops.append((o.id, new))
            if new:
                fresh[o.id] = body

        # Only external gaps can survive a successful trial of these fixture bodies.
        wait = set()
        for n, (o, error) in enumerate(frames):
            if not error:
                missing = set(o.parents + o.auth_deps) - seen - led.ops.keys()
                if not (missing & (mine - listed)):
                    wait.update(missing)
                    continue
                error = "DependsOnRejectedRequest"
            mine.update(seen - led.ops.keys())
            r = receipt(p, self.codes, 2, code=error, failing=(n, o.id if o else None))
            break
        else:
            if wait:
                name = sha(b"a judgment of the model" + u32(len(self.judgments)))[:16].hex()
                self.judgments[name] = key, p["digest"], sorted(wait)
                self.claims[key] = {"digest": p["digest"], "ops": seen}
                return {"outcome": {"waiting": {"count": len(wait), "judgment": name}}}
            if fresh:
                # c0 wakes m1. Do not guess the delivery order of competing wakes.
                rank = {i: n for n, i in enumerate(fresh)}
                if any(rank.get(d, -1) > rank[o.id] for o in map(parse_body, fresh.values())
                       for d in o.parents + o.auth_deps):
                    model(len(fresh) == 2, "a longer out-of-order entry")
                    bodies = list(reversed(fresh.values()))
                else:
                    bodies = list(fresh.values())
                self.commit(bodies)
            r = receipt(p, self.codes, 2, ops)
        self.claims.pop(key, None)
        self.records[key] = r
        return self.answer("entry.submit", p, r)

    # -------------------------------------------------------------- multipart
    def advance(self, ms):
        """The test clock for assemblies. Wall time for grants is separate."""
        model(ms >= 0, "a clock going backwards")
        self.now_ms += ms
        if self.upload and self.now_ms >= self.upload["deadline"]:
            self.upload = None

    def write_begin(self, p):
        if p["creating_key"] != self.key:
            raise Fault(None, None, "CreatingKeyMismatch", {"session_key": self.key})
        if int(p["total_bytes"]) > MIB16:
            raise Fault(None, None, "RequestTooLarge", {"limit": MIB16})
        return self.begin("write", p)

    def frontier_begin(self, p):
        total = int(p["total_bytes"])
        if total < 4 or (total - 4) % 32 or (total - 4) // 32 >= 1 << 32:
            raise Fault("total_bytes", "Value")
        if (total - 4) // 32 > HEADS:
            raise Fault(None, None, "FrontierTooWide", {"limit": HEADS})
        return self.begin("frontier", p)

    def begin(self, kind, p):
        total = int(p["total_bytes"])
        if total < 1:
            raise Fault("total_bytes", "Value")
        if p["part_count"] != -(-total // KIB256):
            raise Fault("part_count", "Value")
        who = kind, p.get("creating_key"), p.get("request_id"), p["digest"], total
        up = self.upload
        if up and up["who"] != who:
            raise Fault(None, None, "AssemblyLimit", {"limit": "Connection"})
        if not up:
            if self.uploads >= MAX_U32:
                raise Fault(None, None, "AssemblyLimit", {"limit": "Connection"})
            if total > self.limits["assemblies_bytes"]:
                raise Fault(None, None, "AssemblyLimit", {"limit": "Host"})
            self.uploads += 1
            up = self.upload = {"id": self.uploads, "who": who, "total": total, "count": p["part_count"],
                                "parts": [], "deadline": self.now_ms + ASSEMBLY_MS}
        return {"upload_id": up["id"], "received": len(up["parts"])}

    def found(self, kind, p):
        up = self.upload
        if not up or up["who"][0] != kind or up["id"] != p["upload_id"]:
            raise Fault(None, None, "UnknownUpload", {})
        if kind == "write" and up["who"][1:4] != (p["creating_key"], p["request_id"], p["digest"]):
            raise self.broken("IdentityChanged")
        return up

    def broken(self, code):
        self.upload = None
        return Fault(None, None, "AssemblyBroken:" + code, {})

    def part(self, kind, p):
        up = self.found(kind, p)
        i, held = p["index"], up["parts"]
        if i > len(held) or i >= up["count"]:
            raise self.broken("Gap")
        data = wire.b64(p["data"])
        if data is None:
            raise self.broken("InvalidBase64")
        if len(data) > min(KIB256, up["total"] - i * KIB256):
            raise self.broken("PartTooLarge")
        if i < len(held) and held[i] != data:
            raise self.broken("PartChanged")
        if i == len(held):
            held.append(data)
        return {"received": len(held)}

    def whole(self, kind, p):
        up = self.found(kind, p)
        raw = b"".join(up["parts"])
        if len(up["parts"]) != up["count"] or len(raw) != up["total"]:
            raise self.broken("Incomplete")
        self.upload = None
        return raw, up["who"][3]

    def write_part(self, p):
        return self.part("write", p)

    def frontier_part(self, p):
        return self.part("frontier", p)

    def write_abort(self, p):
        self.found("write", p)
        self.upload = None
        return {}

    def frontier_abort(self, p):
        self.found("frontier", p)
        self.upload = None
        return {}

    def write_finish(self, p):
        raw, _ = self.whole("write", p)
        method, fields = wire.decode_request(raw)
        wire.need(wire.request_bytes(method, fields) == raw, "the encoder and the decoder disagree")
        own = {k: p[k] for k in ("creating_key", "request_id", "digest")}
        return self.settle_bytes(method, dict(own, **fields), wire.request_digest(raw))

    def frontier_finish(self, p):
        raw, digest = self.whole("frontier", p)
        if hashlib.sha256(raw).hexdigest() != digest:
            raise Fault(None, None, "DigestMismatch", {"computed": hashlib.sha256(raw).hexdigest()})
        heads = [raw[i:i + 32] for i in range(4, len(raw), 32)]
        if int.from_bytes(raw[:4], "big") != len(heads):
            raise Fault("heads", "Mismatch")
        for i in range(1, len(heads)):
            if heads[i - 1] >= heads[i]:
                raise Fault("heads[%d]" % i, "Order")
        return {"version": self.versions(heads)[0]}

    # -------------------------------------------------------------- requests
    def request_status(self, p):
        key = self.key, p["request_id"]
        known = self.records.get(key) or self.claims.get(key)
        if known is None:
            return {"outcome": "unknown"}
        if known["digest"] != p["digest"]:
            return {"outcome": "RequestConflict"}
        return {"outcome": {"receipt": summary(known)} if key in self.records else "waiting"}

    def request_detail(self, p):
        key = self.key, p["request_id"]
        known = self.records.get(key) or self.claims.get(key)
        if known and known["digest"] != p["digest"]:
            raise Fault(None, None, "RequestConflict", {})
        if key not in self.records or known["fingerprint"] != p["fingerprint"]:
            raise Fault(None, None, "PageCursorInvalid:ReceiptChanged", {})
        page = int(p["page"])
        if p["section"] == 1:
            rows = known["ops"][page * OPS_PAGE:][:OPS_PAGE] if page else []
            content = {"ops": rows}
        else:
            raw = base64.b64decode(known["detail"])
            rows = raw[page * DETAIL_PAGE:][:DETAIL_PAGE] if len(raw) > DETAIL_PAGE else b""
            content = {"detail": b64(rows)}
        if not rows:
            raise Fault("page", "NoSuchPage")
        return {"content": content}

    def request_missing(self, p):
        key, digest, missing = self.judgments.get(p["judgment"], ((None, None), None, None))
        if key[0] != self.key:
            raise Fault(None, None, "PageCursorInvalid:WaitingExpired", {})
        if (key[1], digest) != (p["request_id"], p["digest"]):
            raise Fault("judgment", "Mismatch")
        rows = missing[p["page"] * OPS_PAGE:][:OPS_PAGE]
        if not rows:
            raise Fault("page", "NoSuchPage")
        return {"missing": [x.hex() for x in rows]}

    def frontier_heads(self, p):
        heads = self.lookup(p["frontier_ref"])
        rows = heads[p["page"] * OPS_PAGE:][:OPS_PAGE]
        if not rows:
            raise Fault("page", "NoSuchPage")
        return {"heads": [x.hex() for x in rows]}

    # -------------------------------------------------------------- reads
    def query(self, method, p):
        """The SHA-256 of the query a token is for."""
        rows = [(n, t) for n, t, _ in self.schema.params[method] if n not in ("at", "page") and p.get(n, {}) != {}]
        kept = ",".join(wire.quote(n) + ":" + wire.dump(back(self.schema, t, p[n])) for n, t in rows)
        return sha(('{"method":%s,"params":{%s}}' % (wire.quote(method), kept)).encode())

    def resolve(self, method, p, tip, branch=True):
        """Steps 2 to 5 of a read's own checks. Returns the version's ops and its heads as given."""
        led, at = self.ledger, p["at"]
        paged = "page" in p
        if paged and (at == "tip" or "anchor" in at):
            raise Fault("at", "Value")
        if at == "tip":
            return frozenset(led.ops), tip(frozenset(led.ops))
        if "anchor" in at:
            o = led.ops.get(h(at["anchor"]))
            if o is None or o.kind != ANCHOR:
                raise Fault(None, None, "UnknownAnchor", {})
            if branch and o.branch != h(p["branch"]):
                raise Fault(None, None, "AnchorBranchMismatch", {"branch": o.branch.hex()})
            return led.closure(o.data["frontier"]), list(o.data["frontier"])
        if "frontier_ref" in at:
            heads = self.lookup(at["frontier_ref"])
        else:
            heads = [h(x) for x in at["frontier"]]
        if paged:
            t = open_token(p["page"], 2)
            if t is None or len(t) < 65 or t[:32] != self.query(method, p) or t[32:64] != fingerprint(heads) or t[64] != 1:
                raise Fault("page", "Token")
        if any(x not in led.ops or (branch and not led.visible(x, h(p["branch"]))) for x in heads):
            raise Fault(None, None, "PageCursorInvalid:FrontierUnknown" if paged else "UnknownBase", {})
        return led.closure(heads), heads

    def page(self, method, p, rows, position, version, frontier=None, place=None):
        """The rows from the token's place, cut by the knob, and the token of what follows."""
        start = 0
        if "page" in p:
            places = [position(r) for r in rows]
            if place is None:
                place = open_token(p["page"], 2)[65:]
            if place not in places:
                raise Fault("page", "Token")
            start = places.index(place)
        end = min(len(rows), start + self.limits.get("page_rows", NO_LIMIT))
        if frontier:
            sets = [version]
            end = min(end, start + 64)
            for i in range(start, end):
                sets.append(frontier(rows[i]))
                if self.fitting(sets) is None:
                    if i == start:
                        raise Fault(None, None, "ResourceExhausted:Versions", {})
                    end = i
                    break
        more = {}
        if end < len(rows):
            prints = self.fitting([version])
            if prints is None:
                raise Fault(None, None, "ResourceExhausted:Versions", {})
            more = {"next": token(2, self.query(method, p) + prints[0] + b"\x01" + position(rows[end]))}
        return rows[start:end], more

    def branch_read(self, method, p, docs=()):
        """A branch read's ops, and its scope's heads."""
        led, b = self.ledger, h(p["branch"])
        ops, supplied = self.resolve(method, p, lambda v: [])
        pick = led.documents(ops, b) if docs == "all" else docs
        heads = led.scope_heads(ops, pick, b)
        if "page" in p and supplied != heads:
            raise Fault("page", "Token")
        return ops, heads

    @staticmethod
    def node_row(n, tree):
        kind, (parent, name) = tree[n]
        return {"id": n.hex(), "parent": parent.hex(), "name": name, "kind": kind}

    def tree_list(self, p):
        led = self.ledger
        ops, heads = self.branch_read("tree.list", p)
        tree = led.tree(led.dag(ops, "tree", h(p["branch"])))
        rows = sorted((place[1].encode(), n) for n, (_, place) in tree.items() if place and place[0] == h(p["parent"]))
        rows, more = self.page("tree.list", p, rows, lambda r: bytes([len(r[0])]) + r[0] + r[1], heads)
        return dict({"version": self.versions(heads)[0], "nodes": [self.node_row(n, tree) for _, n in rows]}, **more)

    def tree_resolve(self, p):
        led = self.ledger
        for i, c in enumerate(p["components"]):
            if not path_name(c):
                raise Fault(None, None, "InvalidPath", {"component": i})
        ops, heads = self.branch_read("tree.resolve", p)
        tree = led.tree(led.dag(ops, "tree", h(p["branch"])))
        node, kind = {"root": ROOT, "trash": TRASH}[p["root"]], "dir"
        for i, c in enumerate(p["components"]):
            where = lambda: {"version": self.versions(heads)[0], "parent": node.hex(), "component": i}
            if kind != "dir":
                raise Fault(None, None, "PathNotADirectory", where())
            found = sorted(n for n, (_, place) in tree.items() if place == (node, c))
            if not found:
                raise Fault(None, None, "PathNotFound", where())
            if len(found) > 1:
                rows, more = self.page("tree.resolve", p, found, lambda n: u32(i) + n, heads)
                raise Fault(None, None, "AmbiguousPath", dict({"branch": p["branch"]}, **where(), name=c, candidates=[
                    {"id": n.hex(), "kind": tree[n][0]} for n in rows], **more))
            node, kind = found[0], tree[found[0]][0]
        model("page" not in p, "a token on an unambiguous path")
        return {"version": self.versions(heads)[0], "id": node.hex(), "kind": kind}

    def view(self, method, p, runs):
        led, scope, b = self.ledger, p["scope"], h(p["branch"])
        model("page" not in p, "a page of " + method)
        docs = [] if scope == "tree" else "all" if scope == "repository" else [h(x) for x in scope.get("docs", [scope.get("doc")])]
        ops, heads = self.branch_read(method, p, docs)
        tree = led.tree(led.dag(ops, "tree", b))
        parts = []
        if scope in ("tree", "repository"):
            parts.append({"tree": [self.node_row(n, tree) for n in sorted(tree) if tree[n][1]]})
        if docs == "all":
            docs = sorted(n for n in tree if tree[n][0] == "doc")
        for d in docs:
            chars = led.text(led.dag(ops, d, b))
            part = {"doc": d.hex(), "text": "".join(map(led.scalar, chars))}
            parts.append({"doc": dict(part, runs=led.runs(chars)) if runs else part})
        return {"version": self.versions(heads)[0], "parts": parts}

    def view_get(self, p):
        return self.view("view.get", p, True)

    def view_checkout(self, p):
        return self.view("view.checkout", p, False)

    def place(self, i, field=0, offset=0):
        return u64(self.ledger.ops[i].height) + i + bytes([field]) + u32(offset)

    def fragments(self, method, p, ids, heads, make):
        """A token names a row and the first unsent element of its slices."""
        place = None
        field = offset = 0
        if "page" in p:
            raw = open_token(p["page"], 2)
            if len(raw) != 65 + 45:
                raise Fault("page", "Token")
            field, offset = raw[-5], int.from_bytes(raw[-4:], "big")
            place = raw[65:-5] + bytes(5)
        ids, more = self.page(method, p, ids, self.place, heads, place=place)
        rows = [make(self.ledger.ops[i]) for i in ids]
        if field or offset:
            slices = fields_of(rows[0])
            if (field >= len(slices) or offset >= len(slices[field][0][slices[field][1]])
                    or not (offset or any(d[k] for d, k in slices[:field]))):
                raise Fault("page", "Token")
            for i, (d, k) in enumerate(slices[:field + 1]):
                d[k] = d[k][offset:] if i == field else d[k][:0]
        return rows, more

    def history_list(self, p):
        led, want = self.ledger, p.get("filter", {})
        ops, heads = self.branch_read("history.list", p, [h(p["doc"])])
        rows = [i for i in led.order(led.dag(ops, h(p["doc"]), h(p["branch"])))
                if want.get("author") in (None, led.ops[i].author.hex()) and want.get("intent") in (None, led.ops[i].intent.hex())]
        rows, more = self.fragments("history.list", p, rows, heads, self.history_row)
        return dict({"version": self.versions(heads)[0], "rows": rows}, **more)

    def history_row(self, o):
        d = o.data
        payload = {INSERT: lambda: {"insert": {"pos": d["pos"], "text": d["text"]}},
                   DELETE: lambda: {"delete": {"pos": d["pos"], "len": d["len"]}},
                   UNDO: lambda: {"undo": {"target_author": d["author"].hex(), "target_intent": d["intent"].hex()}},
                   REVERT: lambda: {"revert": {"targets": [x.hex() for x in d["targets"]]}}}[o.kind]()
        row = {"op_id": o.id.hex(), "branch": o.branch.hex(), "author": o.author.hex(), "signer": o.signer.hex(),
               "grant": o.grant.hex(), "intent": o.intent.hex()}
        if self.clock:
            row["received_ms_local"] = "1"
        return dict(row, parents=[x.hex() for x in o.parents], auth_deps=[x.hex() for x in o.auth_deps], payload=payload, more=False)

    def anchor_list(self, p):
        led = self.ledger
        tip = lambda v: led.maximal([i for i in v if led.ops[i].target is None])
        ops, heads = self.resolve("anchor.list", p, tip, branch=False)
        rows = [i for i in led.order(ops) if led.ops[i].kind == ANCHOR and led.ops[i].branch == h(p["branch"])
                and p.get("name") in (None, led.ops[i].data["name"])]
        front = lambda i: led.ops[i].data["frontier"]
        rows, more = self.page("anchor.list", p, rows, lambda i: u64(led.ops[i].height) + i, heads, front)
        first, *rest = self.versions(heads, *map(front, rows))
        return dict({"version": first, "anchors": [
            {"id": i.hex(), "name": led.ops[i].data["name"], "message": led.ops[i].data["message"], "frontier": v}
            for i, v in zip(rows, rest)]}, **more)

    def identity_grants(self, p):
        led = self.ledger
        ops, heads = self.resolve("identity.grants", p, led.governance, branch=False)
        mine = {i for i in ops if led.ops[i].kind == GRANT and p.get("grantee") in (None, led.ops[i].data["grantee"].hex())}
        rows = led.order(mine | {i for i in ops if led.ops[i].kind == REVOCATION and led.ops[i].data["grant"] in mine})
        rows, more = self.fragments("identity.grants", p, rows, heads, self.grant_row)
        first, second = self.versions(heads, led.governance(ops))
        return dict({"version": first, "governance": second, "rows": rows}, **more)

    @staticmethod
    def grant_row(o):
        d = o.data
        if o.kind == GRANT:
            g = {"grantee": d["grantee"].hex(), "authors": [
                {"actor": a.hex(), "kind": ACTOR_KINDS[k], "label": s} for a, k, s in d["authors"]], "main": d["main"],
                "proposals": dict(d["proposals"]) if isinstance(d["proposals"], dict) else d["proposals"],
                "caps": d["caps"], "lease_term": str(d["lease"])}
            if d["enrolment"]:
                g["enrolment"] = d["enrolment"].hex()
            payload = {"grant": dict(g, label=d["label"])}
        else:
            payload = {"revocation": {"grant": d["grant"].hex(), "reason": {1: "revoked", 2: "lease_expired"}[d["reason"]]}}
        return {"op_id": o.id.hex(), "signer": o.signer.hex(), "intent": o.intent.hex(), "parents": [x.hex() for x in o.parents],
                "auth_deps": [x.hex() for x in o.auth_deps], "payload": payload, "more": False}

    def branch_alias_list(self, p):
        rows = sorted((n.encode(), b) for n, b in self.aliases.items())
        table = sha(b"".join(lp(n) + b for n, b in rows))
        start = offset = 0
        if "page" in p:
            t = open_token(p["page"], 3)
            if t is None or len(t) != 44:
                raise Fault("page", "Token")
            if t[:32] != table:
                raise Fault(None, None, "PageCursorInvalid:AliasesChanged", {})
            start = int.from_bytes(t[32:40], "big")
            offset = int.from_bytes(t[40:], "big")
            if start >= len(rows) or (offset and offset >= len(rows[start][0].decode())):
                raise Fault("page", "Token")
        end = min(len(rows), start + self.limits.get("page_rows", NO_LIMIT))
        out = {"aliases": [{"branch": b.hex(), "name": n.decode(), "more": False} for n, b in rows[start:end]]}
        if offset:
            out["aliases"][0]["name"] = out["aliases"][0]["name"][offset:]
        if end < len(rows):
            out["next"] = token(3, table + u64(end) + u32(0))
        return out

    def branch_alias_resolve(self, p):
        return {"branch": self.aliases[p["name"]].hex()} if p["name"] in self.aliases else {}

    def view_inclusion(self, p):
        led, b = self.ledger, h(p["branch"])
        _, heads = self.branch_read("view.inclusion", p, "all")
        inside, out = led.closure(heads), []
        for x in map(h, p["ops"]):
            state = "included" if x in inside else "committed_after" if x in led.ops else "unknown"
            out.append({"state": state, "visible": x in led.ops and led.visible(x, b)})
        return {"version": self.versions(heads)[0], "answers": out}

    # -------------------------------------------------------------- streams
    def prefix(self, n):
        """S2 §5.1's fingerprint of the first n commits."""
        fp = sha(wire.DELIVERY + self.generation)
        for i, ops in enumerate(self.ledger.commits[:n], 1):
            fp = sha(wire.DELIVERY + fp + u64(i) + u64(len(ops)) + b"".join(ops))
        return fp

    def binding(self, scope):
        return sha(self.instance) + self.generation + self.repo, MAIN + (b"\0" + bytes(32) if scope == "tree" else b"\x01" + scope)

    def cursor(self, scope, n, heads):
        return token(1, b"".join(self.binding(scope)) + u64(n) + self.prefix(n) + fingerprint(heads))

    def at_commit(self, n):
        return frozenset(i for c in self.ledger.commits[:n] for i in c)

    def scope_at(self, scope, n):
        """The scope's ops and its heads after commit n."""
        ops = self.at_commit(n)
        return self.ledger.dag(ops, scope), self.ledger.scope_heads(ops, [] if scope == "tree" else [scope])

    def live(self):
        return [s for s in self.subs if not s.ended]

    def admit_stream(self, p):
        """The limits both calls share, and the window granted."""
        window = min(p["window_bytes"], self.limits.get("window_max_bytes", NO_LIMIT))
        if (self.numbers >= MAX_U32 or len(self.live()) >= self.limits.get("subscriptions", NO_LIMIT)
                or sum(s.window for s in self.live()) + window > self.limits.get("window_total_bytes", NO_LIMIT)):
            raise Fault(None, None, "ResourceExhausted:Subscriptions", {})
        model(h(p["branch"]) == MAIN, "a stream of a proposal branch")
        return window

    @staticmethod
    def scope_of(p):
        return "tree" if p["scope"] == "tree" else h(p["scope"]["doc"])

    def stream_open(self, p):
        window = self.admit_stream(p)
        s = self.subscribe(self.scope_of(p), window, None)
        if not any(t.snapshot for t in self.live() if t is not s):
            self.snapshot(s)
        return self.opened(s)

    def subscribe(self, scope, window, start):
        self.numbers += 1
        s = Subscription(scope, window, start)
        s.number = self.numbers
        self.subs.append(s)
        return s

    def snapshot(self, s):
        s.n = len(self.ledger.commits)
        scope, n = s.scope, s.n
        dag, heads = self.scope_at(scope, n)
        led = self.ledger
        if scope == "tree":
            tree = led.tree(dag)
            content = {"tree": [self.node_row(x, tree) for x in sorted(tree) if tree[x][1]]}
        else:
            chars = led.text(dag)
            content = {"text": {"text": "".join(map(led.scalar, chars)), "runs": led.runs(chars)}}
        parts = [content] if content.get("tree") or content.get("text", {}).get("text") else []
        size = self.charge(heads, parts)
        if size > self.limits["snapshot_bytes"]:
            return self.reset(s, "SnapshotTooLarge", {"limit": str(self.limits["snapshot_bytes"])})
        refs = self.hold([heads])
        if refs is None:
            return self.reset(s, "ResourceExhausted:Versions")
        self.queue(s, "snapshot.begin", version=self.wire_version(heads, refs[0]))
        for i, c in enumerate(parts):
            self.queue(s, "snapshot.part", part=i, content=c)
        self.queue(s, "snapshot.end", installs=n, parts=len(parts), bytes=str(size), cursor=self.cursor(scope, n, heads),
                   fingerprint=fingerprint(heads).hex())
        self.flush(s)

    def release(self, s):
        if s.snapshot:
            s.snapshot = False
            for other in self.live():
                if other.snapshot:
                    if other.n is None:
                        self.snapshot(other)
                    break

    def opened(self, s):
        return {"subscription": s.number, "window_bytes": s.window}

    def stream_resume(self, p):
        bad = lambda code: Fault(None, None, "CursorInvalid:" + code, {})
        t, scope = open_token(p["cursor"], 1), self.scope_of(p)
        if t is None or len(t) != 201:
            raise Fault("cursor", "Token")
        host, where = self.binding(scope)
        n = int.from_bytes(t[129:137], "big")
        if t[:80] != host:
            raise bad("NewGeneration")
        if t[80:129] != where:
            raise bad("ScopeMismatch")
        if n > len(self.ledger.commits):
            raise bad("AheadOfHead")
        if t[137:169] != self.prefix(n):
            raise bad("PrefixMismatch")
        if t[169:].hex() != p["frontier_fingerprint"] or t[169:] != fingerprint(self.scope_at(scope, n)[1]):
            raise bad("StateMismatch")
        s = self.subscribe(scope, self.admit_stream(p), n)
        self.flush(s)
        return self.opened(s)

    def commit(self, bodies):
        self.ledger.admit(bodies)
        for s in self.live():
            self.flush(s)

    def deliver(self, s, n):
        """Commit n, to a subscription that stands at n - 1."""
        led = self.ledger
        (before, _), (after, heads) = self.scope_at(s.scope, n - 1), self.scope_at(s.scope, n)
        if s.scope == "tree":
            old, new, rows = led.tree(before), led.tree(after), []
            for x in sorted(new):
                places = old.get(x, (None, None))[1], new[x][1]
                if places[0] != places[1]:
                    row = {"id": x.hex(), "kind": new[x][0]}
                    for k, v in zip(("before", "after"), places):
                        if v:
                            row[k] = {"parent": v[0].hex(), "name": v[1]}
                    rows.append(row)
            parts = [{"tree": rows}] if rows else []
        else:
            rows, at = [], set(before)
            for i in led.commits[n - 1]:  # op by op, as the commit admitted them
                if i in after:
                    rows += led.text_changes(frozenset(at), frozenset(at | {i}))
                    at.add(i)
            parts = [{"text": rows}] if rows else []
        s.n = n
        if self.charge(heads, parts) > self.limits["snapshot_bytes"]:
            return self.reset(s, "CursorInvalid:Evicted")
        refs = self.hold([heads])
        if refs is None:
            return self.reset(s, "ResourceExhausted:Versions")
        for i, c in enumerate(parts):
            self.queue(s, "stream.part", part=i, content=c)
        self.queue(s, "commit.end", installs=n, parts=len(parts), cursor=self.cursor(s.scope, n, heads),
                   version=self.wire_version(heads, refs[0]))

    @staticmethod
    def charge(heads, parts):
        """The staged size of a snapshot or a commit."""
        n = CHARGE["stage"] + CHARGE["head"] * len(heads) + CHARGE["part"] * len(parts)
        for c in parts:
            for row in c.get("tree", []):
                if "kind" in row and "name" in row:
                    n += CHARGE["node"] + len(row["name"].encode())
                else:
                    n += CHARGE["tree change"] + sum(len(row[k]["name"].encode()) for k in ("before", "after") if k in row)
            if isinstance(c.get("text"), dict):
                n += len(c["text"]["text"].encode()) + CHARGE["run"] * len(c["text"]["runs"])
            for row in c["text"] if isinstance(c.get("text"), list) else []:
                n += CHARGE["text change"] + len(row.get("insert", {}).get("text", "").encode())
        return n

    def message(self, s, method, **fields):
        s.sent += 1
        return {"jsonrpc": "2.0", "method": method, "params": dict(
            {"subscription": s.number, "message": str(s.sent)}, **fields)}

    def queue(self, s, method, installs=None, **fields):
        s.queue.append((method, installs, fields))

    def reset(self, s, code, detail=None):
        """The last push. It needs no credit, and what was queued is dropped."""
        s.ended, s.queue = True, []
        self.pushes.append(self.message(s, "stream.reset", code=code, detail=detail or {}))
        self.release(s)

    def flush(self, s):
        """Finish the current batch before pulling another, and pull only with credit."""
        credit = s.window - sum(n for i, n in s.lengths.items() if i > s.consumed)
        while not s.ended and credit > 0:
            if not s.queue:
                if s.snapshot or s.n == len(self.ledger.commits):
                    return
                self.deliver(s, s.n + 1)
                if s.ended:
                    return
            method, installs, fields = s.queue[0]
            m = self.message(s, method, **fields)
            size = wire.width(wire.node(m))
            if size > credit:
                s.sent -= 1
                return
            credit -= size
            s.queue.pop(0)
            s.lengths[s.sent] = size
            if installs is not None:
                s.installed[s.sent] = installs
            self.pushes.append(m)
            if method == "snapshot.end":
                self.release(s)

    def subscription(self, p):
        for s in self.subs:
            if s.number == p["subscription"]:
                return s
        raise Fault("subscription", "Value")

    def stream_ack(self, p):
        s = self.subscription(p)
        if s.ended:
            return {}
        n, ahead = int(p["consumed_message"]), Fault(None, None, "InvalidAck", {"sent": str(s.sent)})
        if n > s.sent:
            raise ahead
        consumed = max(n, s.consumed)
        if "applied_cursor" in p:
            t = open_token(p["applied_cursor"], 1)
            if t is None or len(t) != 201 or t[:129] != b"".join(self.binding(s.scope)):
                raise Fault("applied_cursor", "Token")
            done = [c for m, c in s.installed.items() if m <= consumed]
            if not done or not min(done) <= int.from_bytes(t[129:137], "big") <= max(done):
                raise ahead
        s.consumed = consumed
        self.flush(s)
        return {}

    def stream_close(self, p):
        s = self.subscription(p)
        s.ended, s.queue = True, []
        self.release(s)
        return {}


READS = {"tree.list", "tree.resolve", "view.get", "view.checkout", "history.list", "anchor.list", "identity.grants",
         "view.inclusion"}


def back(schema, t, v):
    """A decoded value as JSON again, its members in the table's order."""
    many, item, one = wire.TYPE.match(t).groups()[:3]
    if many:
        return [back(schema, item, x) for x in v]
    if one in schema.types:
        kind, rows = schema.types[one]
        if kind == "struct":
            return wire.Obj([(n, back(schema, ty, v[n])) for n, ty, _ in rows if n in v])
        if isinstance(v, str):
            return v
        (name, x), = v.items()
        return wire.Obj([(name, back(schema, {r[0]: r[1] for r in rows}[name], x))])
    return v if isinstance(v, (bool, str)) else wire.Num(v)
