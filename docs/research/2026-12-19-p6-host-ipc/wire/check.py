#!/usr/bin/env python3
"""Checks the P6 wire document and its examples (docs/work/2-p6-wire.md, part 0 of P6).

Standard library only. It shares no code with gen.py and imports nothing from it.

- wire.py reads the document's tables as the schema, and decodes messages by them.
- host.py is a small model of the host. Every `host` example is replayed on it, and the example must be
  what the model answers.
- This file holds the rest: the document against S2 and code.rs, the `codec` examples, the coverage
  and the sizes.
- controls.py damages all of it.

    check.py              check the document and every example
    check.py --sizes      print the constructed cases, for the document's "Sizes" table
    check.py --controls   damage the inputs one rule at a time; its own rule must find each
    check.py --sweep      sample changes of examples and tables as listed in controls.py
"""

import base64
import copy
import functools
import hashlib
import json
import os
import re
import sys
import unicodedata

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import host  # noqa: E402
import wire  # noqa: E402
from host import Host, Rejected, string  # noqa: E402
from wire import (MESSAGE_LIMIT, TAGS, TYPE, Answer, Bad, Decoder, Doc, Fault, Obj, Syntax, dump, ids, need, node,  # noqa: E402
                  parse_json, steps, u16, u32, u64, width)

REPO = os.path.normpath(os.path.join(HERE, "..", "..", "..", ".."))
RESEARCH = os.path.join(REPO, "docs", "research")
DOC = os.path.join(REPO, "docs", "work", "2-p6-wire.md")
S2 = os.path.join(REPO, "docs", "work", "2-s2.md")
CODE_RS = os.path.join(REPO, "crates", "deve-model", "src", "code.rs")
EXAMPLES = os.path.join(HERE, "examples.json")
VECTORS = {n: os.path.join(RESEARCH, d, "vectors.json") for n, d in (
    ("B5", "2026-11-24-b5-vectors"), ("P5", "2026-12-15-p5-vectors"), ("S1", "2026-12-05-s1-record-vectors"),
    ("S2", "2026-12-02-s2-vectors"))}


# ------------------------------------------------------------------ S2 and code.rs
def recorded_codes(text):
    out, tag = {}, None
    body = text[text.index("codes! {"):]
    for line in body.split("\n"):
        m = re.match(r"\s*(0x[0-9a-f]{4}) => \{", line)
        if m:
            tag = int(m.group(1), 16)
        m = re.match(r'\s*\w+ => "([^"]+)",', line)
        if m:
            out[m.group(1)] = tag
        if re.match(r"\s*unrecorded \{", line):
            break
    need(len(out) > 80, "code.rs: only %d recorded codes" % len(out))
    return out


def s2_section(text, start, stop):
    a = text.index(start)
    return text[a:text.index(stop, a)]


def s2_methods(text):
    part = s2_section(text, "## §6 The command catalog", "### 6.1")
    found = set(re.findall(r"`([a-z]+(?:\.[a-z]+)+)[`(]", part)) | set(re.findall(r"`(hello)\(", part))
    need(len(found) > 35, "S2 §6: only %d methods" % len(found))
    return found


def s2_codes(text):
    """The unrecorded codes of §8's two tables, and ClockUnavailable."""
    out = {"ClockUnavailable"}
    for start, stop in (("**Checks of the call and the session**", "**Reads**"),
                        ("**Reads** (no write", "**The CLI only (L):**")):
        for line in s2_section(text, start, stop).split("\n"):
            if not line.startswith("| `"):
                continue
            for c in re.findall(r"`([^`]+)`", re.split(r"(?<!\\)\|", line)[1]):
                m = re.match(r"(\w+)\{(.*)\}$", c)
                if m:
                    out |= {m.group(1) + ":" + s.strip() for s in m.group(2).split("\\|")}
                else:
                    out.add(c)
    need(len(out) > 40, "S2 §8: only %d codes" % len(out))
    return out


# Codes and methods of this document that S2's own tables do not list, each with its source.
ADDED_CODES = {
    "NotInitialized": "S2's errata, row 4c", "InitLedgerNotEmpty": "S2's errata, row 4c",
    "UnknownAnchor": "S2's errata, §5.6", "AnchorBranchMismatch": "S2's errata, §5.6",
    "StoreCorrupt": "S2 §8, the host's start", "CounterOverflow": "S2 §8, the host's start",
    "SignRefused": "S2 §8, P4's key files (W12)", "DeviceKeyUnavailable": "O5, W12", "StoreIo": "O5",
    "StoreStopped": "O5", "BuilderDefect": "P5-6 step 3, W14", "ResourceExhausted:Versions": "O5",
    "ResourceExhausted:Subscriptions": "O5", "OpenFailed": "ADR 0029, a store refused at `hello`",
}
ADDED_METHODS = {"frontier.heads": "O5"}

# What P6 gives each start code to report.
START_CODES = {**dict.fromkeys(["StoreMissing", "StoreLocked", "LocksUnsupported", "StoreCorrupt", "PinMismatch",
                                "LimitsLowered", "CounterOverflow", "StoreIo", "DeviceKeyUnavailable",
                                "DerivedMissing", "DeviceLocked", "DeviceBusy", "FolderStopping", "RepeatedCrash"], []),
               "SchemaUnsupported": ["found"], "EndpointRefused": ["path", "reason", "errno", "Io"]}

# S2 §4.1: the four standard numbers; everything else is -32000.
NUMBERS = {"ParseError": -32700, "InvalidRequest": -32600, "MethodNotFound": -32601, "InvalidParams": -32602,
           "SplicesOutOfOrder": -32602, "AliasReserved": -32602}

# Every bound the document puts on a list or a Text, with its source.
BOUNDS = {
    ("Version", "heads"): (0, 64),                # S2 §5.6: listed up to 64
    ("Scope", "docs"): (0, 30000),                # P6, "Versions, pages and tokens"
    ("Receipt", "ops"): (0, 1024), ("DetailPage", "ops"): (1, 1024),    # S2 §1.5
    ("request.missing", "missing"): (1, 1024),    # S2 §1.5
    ("frontier.heads", "heads"): (1, 1024),       # S2 §5.6, O5
    ("anchor.list", "anchors"): (0, 64),          # P6, "Versions, pages and tokens"
    ("entry.submit", "frames"): (1, None),        # S2 §1.4
    ("AnchorRow", "message"): (0, 16384),         # B5 §A.6
    **{(t, "name"): (1, 255) for t in ("Node", "Placement", "AmbiguousDetail", "AnchorRow")},   # B5 §A.6
    **{(t, "label"): (0, 128) for t in ("Grant", "AuthorEntry")},                               # B5 §A.6
}

# "Tokens": each kind's fields with their widths, and what the positions are made of.
# The fields whose elements strictly increase; every other collection is a list. And the integers under 32 bits.
SET_FIELDS = {"heads", "frontier", "docs", "parents", "auth_deps", "targets", "list", "base", "missing"}
NARROW = {"section": "u8", "method_version": "u16", "detail_tag": "u16", "caps": "u16", "readable_versions": "u16"}
SIZE_BOUNDS = {"1,148", "4,096", "8,192", "262,144", "2,010,001", "2,097,152"}
MESSAGES = [
    '{"jsonrpc":"2.0","id":<call ID>,"method":<name>,"params":{…}}', '{"jsonrpc":"2.0","id":<call ID>,"result":{…}}',
    '{"jsonrpc":"2.0","id":<call ID or null>,"error":{"code":<number>,"message":<code>,"data":{"code":<code>,"detail":{…}}}}',
    '{"jsonrpc":"2.0","method":<name>,"params":{…}}']
# Found once the assembly is complete and gone: after `write.finish`'s bytes, or after either finish's.
AT_FINISH = {**{c: "same; gone at `write.finish`" for c in (
    "MethodNotFound", "SplicesOutOfOrder", "AliasReserved", "RepositoryMismatch", "RequestConflict", "NotInitialized",
    "InitLedgerNotEmpty", "CommandNeedsHostSession", "AuthorNotBound", "ClockUnavailable", "SignRefused",
    "DeviceKeyUnavailable", "BuilderDefect")},
    "InvalidParams": "same; gone at a `finish` that found it", "DigestMismatch": "same; gone at a `finish`"}
TOKENS = {
    1: [("SHA-256(instance)", 32), ("generation", 16), ("repo", 32), ("branch", 16), ("scope", 1), ("DocId", 32), ("n", 8),
        ("prefix fingerprint", 32), ("version fingerprint", 32)],
    2: [("query", 32), ("version fingerprint", 32), ("order", 1), ("position", None)],
    3: [("table fingerprint", 32), ("row", 8), ("offset", 4)],
}
POSITIONS = {
    "tree.list": "`name length: u8 ‖ name ‖ NodeId[32]`",
    "tree.resolve": "`component: u32 ‖ NodeId[32]`",
    "view.get view.checkout": "`0x00 ‖ NodeId[32]` in the tree, or `0x01 ‖ DocId[32] ‖ scalar offset: u32`",
    "anchor.list": "`h: u64 ‖ OpId[32]`",
    "history.list identity.grants": "`h: u64 ‖ OpId[32] ‖ field: u8 ‖ offset: u32`",
}

# S2 §4.2's refusals: the rules that the examples must make the decoder apply.
REFUSALS = """duplicate member|duplicate member after unescaping|nested duplicate member|unknown member|
nested unknown member|unknown variant|wrong type|null|upper-case hex|short hex|base64 alphabet|base64 padding|
base64 pad bits|base64 whitespace|signature length|lone surrogate|negative integer|negative zero|fraction|exponent|
integer out of range|u64 as a number|u64 leading zero|u64 out of range|a number as a boolean|set out of order|
set with a duplicate|splices out of order|missing member""".replace("\n", "").split("|")
EQUALS = ["surrogate pair", "member order", "whitespace", "equivalent escapes", "no normalization"]

# ------------------------------------------------------------------ rejected receipts
# The refusals of a command before it signs: no op failed (S2 §1.6, §8).
BEFORE_SIGNING = {
    "UnknownBase", "NodeNotInBase", "TargetTrashed", "TargetUnplaced", "NotTrashedInBase", "DescendantsChanged",
    "NameExists", "WouldCreateCycle", "BaseNotRepresentable", "AliasChanged", "BaseConflict", "NodeChanged",
    "NodeNotPlaced", "NotADirectoryTarget", "SigningRefused", "AliasNotAuthorized", "TooManyChanges"}
# B5's names that a command also answers before it signs.
EITHER = {"EmptyUndo", "InvalidRevert", "OutOfRange"}


def check_rejection(r, form):
    """Which op failed, by the code and the form (S2 §1.6, B5 §A.4 and §A.7)."""
    code, f = r["state"]["rejected"]["code"], r["state"]["rejected"].get("failing")
    family = code.split(":")[0]
    if family in BEFORE_SIGNING:
        need(form == 1 and f is None, "%s: only a command gets it, before it signs" % code)
    elif form == 1 and f is None:
        need(code in EITHER, "%s: its failing op" % code)
    else:
        need(f is not None, "%s: its failing op" % code)
        need(form == 2 or code not in ("DependsOnRejectedRequest", "Malformed{framing}"), "%s: only an entry gets it" % code)
        if form == 2:
            # S2 §1.4: version, repo, form, count, then at least the blob length per frame.
            need(f["index"] < (host.MIB16 - 39) // 4, "%s: its frame index" % code)
        need(("op" in f) == (code != "Malformed{framing}"), "%s: its failing op's ID" % code)


class Bytes:
    """A reader of a detail's bytes."""

    def __init__(self, b):
        self.b, self.i = b, 0

    def take(self, n):
        need(self.i + n <= len(self.b), "a detail that is cut")
        self.i += n
        return self.b[self.i - n:self.i]

    def num(self, n):
        return int.from_bytes(self.take(n), "big")

    def seq(self, read):
        """S1's `Seq`."""
        return [read() for _ in range(self.num(8))]

    def option(self, read):
        tag = self.num(1)
        need(tag in (0, 1), "a detail's option")
        return read() if tag else None

    def end(self):
        need(self.i == len(self.b), "a detail with a trailer")


def sorted_ids(rows, what):
    need(all(a < b for a, b in zip(rows, rows[1:])), "%s out of order" % what)


def check_tree_detail(code, b):
    """Tag 0x0012: the named nodes' positions must show what the code says (S1 §3)."""
    place = lambda: (b.take(32), b.take(b.num(4)).decode())
    rows = b.seq(lambda: (b.take(32), b.option(place), b.option(place)))
    b.end()
    sorted_ids([n for n, _, _ in rows], "%s: its nodes" % code)
    old, now = {n: p for n, p, _ in rows}, {n: p for n, _, p in rows}
    family, _, sub = code.partition(":")
    is_under = lambda n, d: now[n] is not None and now[n][0] == d
    dead = [n for n in now if now[n] is None or now[n][0] == host.TRASH]
    if family == "NodeChanged":
        (n, p, q), = rows
        i = ("parent", "name").index(sub)
        ok = p and q and p[i] != q[i]
    elif family == "NodeNotInBase":
        ok = len(rows) == 1 and rows[0][1] is None
    elif family == "NotTrashedInBase":
        ok = len(rows) == 1 and rows[0][1] and rows[0][1][0] != host.TRASH
    elif family == "NotADirectoryTarget":
        ok = len(rows) == 1 and not dead
    elif family in ("NodeNotPlaced", "TargetTrashed", "TargetUnplaced"):
        ok = len(rows) in (1, 2) and len(dead) == 1
        if ok and family != "NodeNotPlaced":
            ok = (now[dead[0]] is None) == (family == "TargetUnplaced")
        # The other one hangs below the dead one, perhaps not directly.
        ok = ok and all(now[n][0] not in (host.ROOT, n) for n in now if n not in dead)
    elif family == "NameExists":
        # The holders share one place. The node, when there is one, has that parent (a rename) or that name.
        held = [q for _, _, q in rows]
        rest = [(q, held[:i] + held[i + 1:]) for i, q in enumerate(held)]
        ok = held and None not in held and (len(set(held)) == 1 or any(
            len(set(others)) == 1 and (q[0] == others[0][0] or q[1] == others[0][1]) for q, others in rest))
    elif family == "WouldCreateCycle":
        ok = len(rows) == 1 or (len(rows) == 2 and any(is_under(a, c) for a in now for c in now if a != c))
    elif family == "DescendantsChanged":
        top = [n for n in now if any(is_under(m, n) for m in now)]
        ok = len(rows) > 1 and top and any(now[n] != old[n] for n in now if n not in top)
    else:
        raise Bad("%s: no tree code" % code)
    need(ok, "%s: its nodes do not show it" % code)


def check_detail(code, tag, detail, key, known):
    """A rejected or committed receipt's detail, where this checker knows its layout."""
    b = Bytes(detail)
    if tag in (0, 1):
        need(not detail, "a detail under tag %d" % tag)
    elif tag == 2:
        need(len(detail) == 32, "a created node's detail")
    elif tag == 3:
        def dag():
            kind = b.num(1)
            need(kind in (1, 2), "a DAG's tag")
            at = bytes([kind]) + b.take(32)
            need(b.num(1) in (0, 1), "a visible_changed flag")
            return at
        sorted_ids(b.seq(dag), "the DAGs")
        b.end()
    elif tag == 0x11:
        kind = b.num(1)
        b.take(32)
        count, size, limit = b.num(8), b.num(8), b.num(8)
        b.end()
        need(kind in (1, 2) and size > limit and count, "%s: its sizes" % code)
    elif tag == 0x12:
        check_tree_detail(code, b)
    elif tag == 0x13:
        reason = b.num(1)
        rows = b.seq(lambda: (b.take(32), b.option(lambda: b.num(8)), b.seq(lambda: b.take(32))))
        b.end()
        sorted_ids([g for g, _, _ in rows], "%s: its grants" % code)
        for grant, expiry, revoked in rows:
            sorted_ids(revoked, "%s: its revocations" % code)
            if grant in known:
                g = known[grant]
                need(g.kind == host.GRANT and g.data["grantee"].hex() == key, "%s: its grantee" % code)
                need(expiry == (g.data["lease"] or None), "%s: its lease" % code)
            need(expiry != 0 and (expiry is not None or revoked), "%s: an eligible grant" % code)
            for i in revoked:
                if i in known:
                    rev = known[i]
                    need(rev.kind == host.REVOCATION and rev.data["grant"] == grant, "%s: its revocation target" % code)
        first = 1 if any(r for _, _, r in rows) else 2 if any(e is not None for _, e, _ in rows) else 3
        need(reason == ("Revoked", "LeaseExpired", "NoGrant").index(code.split(":")[1]) + 1, "%s: its reason" % code)
        need(reason == first, "%s: its grants do not show it" % code)


def complete_receipt(r, form, known):
    raw = base64.b64decode(r["detail"])
    need(len(raw) == int(r["detail_bytes"]), "a receipt's detail length")
    need(len(r["ops"]) == int(r["op_count"]), "a receipt's op count")
    code = None if r["state"] == "committed" else r["state"]["rejected"]["code"]
    check_detail(code, r["detail_tag"], raw, r["creating_key"], known)
    need(host.receipt_fingerprint(r, form) == r["fingerprint"], "a receipt's fingerprint")


def check_receipt(r, codes, form):
    n, size = int(r["op_count"]), int(r["detail_bytes"])
    need(len(r["ops"]) == min(n, 1024), "a receipt's inline ops")
    need(("detail" in r) == (size <= 65536), "a receipt's inline detail")
    code = None
    if r["state"] == "committed":
        need(r["detail_tag"] in (0, 1, 2, 3, 4), "a committed receipt's detail tag")
        need(r["detail_tag"] != 1 or n == 0, "an already achieved command with ops")
        need(form == 1 or r["detail_tag"] == 0, "an entry's detail")
        need(form == 1 or n, "an entry without ops")
    else:
        code = r["state"]["rejected"]["code"]
        need(n == 0, "a rejected receipt lists ops")
        need(codes.get(code) is not None, "%s is no recorded code" % code)
        need(codes[code] == r["detail_tag"], "%s: its detail tag" % code)
        check_rejection(r, form)


def check_version(v):
    need(("heads" in v) == (v["count"] <= 64), "a version's heads: %s" % v["count"])
    if "heads" in v:
        need(len(v["heads"]) == v["count"], "a version's count")
        need(hashlib.sha256(ids(v["heads"])).hexdigest() == v["fingerprint"], "a version's fingerprint")


def walk(v, doc, t, visit):
    """Visits every decoded struct with its type name."""
    many, item, one, _, _ = TYPE.match(t).groups()
    if many:
        for x in v:
            walk(x, doc, item, visit)
    elif one in doc.types:
        kind, rows = doc.types[one]
        if kind == "choice":
            if isinstance(v, dict):
                (name, x), = v.items()
                walk(x, doc, dict((r[0], r[1]) for r in rows)[name], visit)
        else:
            walk_fields(v, doc, rows, one, visit)


def walk_fields(v, doc, rows, name, visit):
    visit(name, v)
    for n, t, _ in rows:
        if n in v:
            walk(v[n], doc, t, visit)


# ------------------------------------------------------------------ paths in an example
def steps_of(path):
    return [int(k) if k.isdigit() else k for k in re.findall(r"[^.\[\]]+", path)]


def get(v, path):
    try:
        for k in steps_of(path):
            v = v[k]
    except (KeyError, IndexError, TypeError):
        raise Bad("no %s" % path)
    return v


def put(v, path, value):
    get(v, path)
    for k in steps_of(path)[:-1]:
        v = v[k]
    v[steps_of(path)[-1]] = value


@functools.lru_cache(None)
def detail_ops():
    """The leased grant and the 2,100 root revocations, each reconstructed as a B5 body."""
    b5 = json.loads(read(VECTORS["B5"]))
    g1, g4 = (host.parse_body(bytes.fromhex(b5["ops"][n]["body"])) for n in ("g1", "g4"))

    def op(parent, intent, **payload):
        row = {"signer": parent.signer.hex(), "parents": [parent.id.hex()], "auth_deps": [],
               "intent": "%032x" % intent, "payload": payload}
        return host.parse_body(encode_grant(parent.repo, row))

    lease = op(g1, 3001, grant={"grantee": b5["keys"]["K"], "main": True, "proposals": "any", "caps": 31,
                               "authors": [{"actor": b"P".ljust(32, b"\0").hex(), "kind": "person", "label": "P"}],
                               "label": "leased", "lease_term": "1800000000"})
    revoked = [op(g4, i, revocation={"grant": g4.id.hex(), "reason": "revoked"}) for i in range(1, 2101)]
    return lease, {o.id: o for o in revoked}


def filled(e):
    """The example with its generated values written out."""
    if "fill" not in e and "repeat" not in e:
        return e
    e = copy.deepcopy(e)
    for path, f in e.get("fill", {}).items():
        need(set(f) <= {"head", "zeros", "unit", "times", "ids", "revocations", "from", "to"}, "its fill")
        need(get(e, path) == "", "its fill: a value is there")
        raw = base64.b64decode(f.get("head", "")) + bytes(f.get("zeros", 0))
        raw += base64.b64decode(f.get("unit", "")) * f.get("times", 1)
        if "revocations" in f:
            revocations = detail_ops()[1]
            need(f["revocations"] == len(revocations), "its revocation count")
            raw += b"".join(sorted(revocations))
        raw += b"".join(i.to_bytes(32, "big") for i in range(1, f.get("ids", 0) + 1))
        put(e, path, base64.b64encode(raw[f.get("from", 0):f.get("to", len(raw))]).decode())
    for path, n in e.get("repeat", {}).items():
        one = get(e, path)
        need(len(one) == 1, "its repeat")
        put(e, path, one * n)
    e.pop("fill", None)
    e.pop("repeat", None)
    return e


# ------------------------------------------------------------------ the replay
class Exchange:
    """What the model did with one example."""

    def __init__(self):
        self.reply, self.pushes, self.close = None, [], None
        self.text = self.method = self.params = self.error = self.why = None
        self.before = self.after = None  # the assembly
        self.http = None
        self.form = 1  # the form of the request that the answer is about


class Play:
    """One chain of `host` examples on a fresh store, host and connection."""

    def __init__(self, run, main):
        self.run, self.main = run, main
        store = run.data["stores"].get(main.get("store"))
        need(store, "its store")
        need(all(main[k] == k2[k] for k in ("store",) for k2 in map(run.named, main.get("before", []))),
             "its chain is on another store")
        self.host = Host(run.doc, run.codes, run.data["fixture"], store, run.bodies, run.keys, main.get("limits", {}))
        self.actual = {}

    def all(self):
        """The exchange of the last example."""
        names = self.main.get("before", [])
        need(len(set(names)) == len(names) and self.main["id"] not in names, "before: an example twice")
        chain = [self.run.named(n) for n in names] + [self.main]
        need(all(x["class"] == "host" for x in chain), "before: an example that cannot be replayed")
        self.hello = False
        for i, x in enumerate(chain):
            need(x.get("connection", "new") == "new" and x.get("session", "new") == "new", "its connection or session")
            new = "connection" in x
            if new:
                self.host.connect()
                self.hello = False
            if (i == 0 or new) and "session" not in x:
                self.one(dict(self.run.named("hello"), session="new"))
                need(self.hello, "the first hello fails")
            got = self.actual[x["id"]] = self.one(x)
            need(not got.close or x is self.main, "before: %s closes the connection" % x["id"])
        return got

    def text_of(self, x):
        need(("send" in x) + ("raw" in x) + ("size" in x) == 1, "send, raw or size")
        if "raw" in x:
            return x["raw"]
        send = copy.deepcopy(filled(x)["send"])
        for path, where in x.get("use", {}).items():
            need(isinstance(where, str) and where.count("#") == 1, "use: expected example#path")
            name, at = where.split("#")
            need(name in self.actual, "use: %s did not run before" % name)
            need(get(send, path) == get(self.run.named(name), at), "use: the value it shows")
            put(send, path, get({"reply": self.actual[name].reply, "pushes": self.actual[name].pushes}, at))
        return dump(node(send))

    def one(self, x):
        out, h, doc = Exchange(), self.host, self.run.doc
        if "http" in x:
            out.http = 503 if h.limits.get("connections") == 1 else 400
            return out
        out.before = h.upload
        if "size" in x:
            need(x["size"] == MESSAGE_LIMIT + 1, "its size")
            return self.refused(out, Answer(None, "MessageTooLarge", {"limit": MESSAGE_LIMIT}, True))
        try:
            out.text = self.text_of(x)
            seen = set()
            id_, out.method, out.params = steps(doc, out.text, self.hello, x.get("binary", False), h.window_min(), h.marked, seen)
            self.run.calls |= seen
        except Answer as a:
            return self.refused(out, a)
        try:
            result = h.call(out.method, out.params)
            if out.method == "hello":
                self.hello = True
            out.reply = {"jsonrpc": "2.0", "id": id_, "result": result}
        except Fault as f:
            return self.refused(out, Answer(id_, f.code, f.detail, "close" in doc.errors[f.code][0], f.why))
        out.pushes, out.after = h.pushes, h.upload
        out.form = h.forms.get((h.key, out.params.get("request_id")), 1)
        return out

    def refused(self, out, a):
        """An error, a bare close, or nothing."""
        h = self.host
        out.error, out.why, out.pushes = a.code, a.why, []
        if a.detail is not None:
            out.reply = {"jsonrpc": "2.0", "id": a.id, "error": {
                "code": NUMBERS.get(a.code, -32000), "message": a.code, "data": {"code": a.code, "detail": a.detail}}}
        if a.close:
            out.close = {"code": {"MessageTooLarge": 1009}.get(a.code, 1008), "reason": a.code}
            h.upload = None
        out.after = h.upload
        return out


class Same:
    """Compares an example with the model's exchange. The host's own names match one to one."""
    NAMES = {"frontier_ref", "judgment"}
    LOOSE = {"cursor", "received_ms_local"}
    FIXTURE = {"hello": {"result.instance", "result.challenge", "result.limits.snapshot_bytes", "result.limits.read_deadline_ms"},
               "repo.status": {"result.instance"}}

    def __init__(self, method=None, there=None, back=None, limits=()):
        self.there, self.back = {} if there is None else there, {} if back is None else back
        self.volatile = set()
        self.fixture = self.FIXTURE.get(method, set()) - {"result.limits." + k for k in limits}

    def value(self, want, got, path):
        need(type(want) is type(got) or (isinstance(want, str) and isinstance(got, str)),
             "%s: the model has %s" % (path, dump(node(got))[:200]))
        if isinstance(want, dict):
            need(list(want) == list(got), "%s: the members %s, the model has %s" % (path, list(want), list(got)))
            for k in want:
                self.value(want[k], got[k], path + "." + k)
            return
        if isinstance(want, list):
            need(len(want) == len(got), "%s: %d elements, the model has %d" % (path, len(want), len(got)))
            for i, (a, b) in enumerate(zip(want, got)):
                self.value(a, b, "%s[%d]" % (path, i))
            return
        key = path.split(".")[-1]
        short = re.sub(r"^reply\.", "", path)
        if key in self.NAMES | self.LOOSE or short in self.fixture:
            self.volatile.add(short)
        if key in self.NAMES:
            need(re.match(r"[0-9a-f]{32}\Z", want), "%s: its form" % path)
            need(self.there.setdefault(want, got) == got and self.back.setdefault(got, want) == want,
                 "%s: one name for two things, or two for one" % path)
        elif key == "received_ms_local":
            need(re.match(r"[1-9][0-9]{12}\Z", want), "%s: its form" % path)
        else:
            need(want == got, "%s: %s, the model has %s" % (path, dump(node(want))[:200], dump(node(got))[:200]))


# ------------------------------------------------------------------ all the checks
class Run:
    def __init__(self, doc_text, s2, code_rs, data, vectors, s1, p6):
        self.s1, self.p6 = s1, p6
        self.doc, self.codes = Doc(doc_text), recorded_codes(code_rs)
        self.s2, self.data, self.vectors = s2, data, vectors
        self.keys = vectors["B5"]["keys"]
        self.bodies = {n: bytes.fromhex(o["body"]) for n, o in vectors["B5"]["ops"].items()}
        for name in ("gH", "gU"):
            self.bodies[name] = bytes.fromhex(vectors["P5"]["p5_fixture_ops"][name]["body"])
        lease, revocations = detail_ops()
        self.ops = {**revocations, lease.id: lease}
        for body in self.bodies.values():
            op = host.parse_body(body)
            self.ops[op.id] = op
        self.known = set(self.keys.values()) | {x["inputs"]["creating_key"] for x in vectors["S1"]["core"] + vectors["S1"]["extra"]}
        self.by_id = {e["id"]: e for e in data["examples"]}
        self.seen, self.calls, self.used, self.carried = set(), set(), set(), set()
        self.rules, self.whys, self.equal, self.receipt_codes, self.http = set(), set(), set(), set(), set()

    def named(self, name):
        need(name in self.by_id, "no example %s" % name)
        return self.by_id[name]

    def all(self):
        self.catalog()
        names = [e["id"] for e in self.data["examples"]]
        need(len(set(names)) == len(names), "an example ID twice")
        found = []
        for e in self.data["examples"]:
            found += ["%s: %s" % (e["id"], x) for x in self.one(e)]
        need(not found, "\n".join(found))
        self.pages()
        self.coverage()
        self.sizes()

    def one(self, e):
        self.exchange = None
        try:
            self.exchange = self.example(e)
        except Fault as f:
            return ["the host's own message fails: %s %s" % (f.code, f.detail)]
        except Rejected as r:
            return ["the model refuses: %s" % r.code]
        except (Bad, Syntax) as b:
            return [str(b) or type(b).__name__]
        except (KeyError, IndexError, TypeError, ValueError, AttributeError) as b:
            return ["malformed: %s %s" % (type(b).__name__, b)]
        return []

    # -------------------------------------------------------------- the document
    def catalog(self):
        d = self.doc
        want = s2_methods(self.s2) | set(ADDED_METHODS)
        need(set(d.params) == want, "methods: %s" % sorted(set(d.params) ^ want))
        want = s2_codes(self.s2) | set(ADDED_CODES)
        need(set(d.errors) == want, "codes: %s" % sorted(set(d.errors) ^ want))
        need(d.start == START_CODES, "start codes: %s" % sorted(
            n for n in set(d.start) | set(START_CODES) if d.start.get(n) != START_CODES.get(n)))
        for a in TAGS:
            for b in TAGS:
                need(a is b or not b.startswith(a), "domain tags: %s is a prefix of %s" % (a, b))
        need(set(d.pushes) == {"snapshot.begin", "snapshot.part", "snapshot.end", "stream.part", "commit.end",
                               "stream.reset"}, "pushes")
        reset = {n: t for n, t, _ in d.pushes["stream.reset"]}
        need(d.errors["SnapshotTooLarge"][2] == reset["detail"], "SnapshotTooLarge: its detail")
        for c, (ways, number, detail) in d.errors.items():
            need((detail is None) == (set(ways) == {"close"}), "%s: its detail" % c)
            want = AT_FINISH.get(c) or ("gone" if "close" in ways or c == "StoreStopped" or c.startswith("AssemblyBroken") else "same")
            need(d.after[c][1] == want, "%s: its assembly" % c)
            need(number is None or number == NUMBERS.get(c, -32000), "%s: its number" % c)
            gone = "close" in ways or c == "StoreStopped"
            need((d.after[c][0] == "closed") == gone, "%s: its connection" % c)
        rows = d.rows[("Close code", "Reason", "When")]
        need([r[0] for r in rows] == ["1008", "1009", "1011", "1001"], "close codes")
        self.closes = {r: int(c) for c, row, _ in rows for r in re.findall(r"`(\w+)`", row)}
        need(set(self.closes) == {c for c, (ways, _, _) in d.errors.items() if "close" in ways}, "close reasons")
        need(self.closes["MessageTooLarge"] == 1009 and all(
            (self.closes[c] == 1011) == (c in FATAL or c == "OpenFailed") for c in self.closes if c != "MessageTooLarge"), "close codes")
        need(all(len(r) <= 123 for r in self.closes), "a close reason over 123 bytes")
        self.constants()
        self.sources()

    def sources(self):
        """Only these passages of the signed texts are pinned in addition to the catalog."""
        for phrase in ("A page holds at most 1,024", "at most 64 KiB per page",
                       "Every flag is B5's answer for that frame", "is absent for a zero term"):
            need(phrase in self.s1, "S1 records: " + phrase)
        for phrase in ("16 MiB per request", "256 KiB per decoded part", "at most 64 parts",
                       "60 s from `begin`", "64 MiB across all assemblies", "at most 65,536, in base64"):
            need(phrase in self.s2, "S2 limits: " + phrase)
        versions = s2_section(self.p6, "## Versions, pages and tokens", "## `init` and the identity commands")
        for phrase in ("at most 64", "1,024 per page", "30,000 document IDs", "2,093,056 bytes",
                       "1,048,000 U+0000", "at most 1,148 bytes", "524,287 of them",
                       wire.TOKEN.decode().replace("\0", "\\0")):
            need(phrase in versions, "P6 bounds and tokens: " + phrase)

    def constants(self):
        """The numbers and lists of the document, against the ones written here and in host.py."""
        d = self.doc
        names = lambda cell: set(re.findall(r"`(\w+)`", cell))
        values = {k: names(c) for c, form, _ in d.rows[("Name", "JSON", "Meaning")] for k in [(form, _.split(" lower")[0])]}
        need(values.get(("string", "64")) == wire.HEX32 and values.get(("string", "32")) == wire.HEX16, "the IDs' names")
        need(set().union(*values.values()) == wire.HEX32 | wire.HEX16 | wire.PLAIN_TYPES, "the values' names")
        need([r[1].strip("`") for r in d.rows[("Message", "Form")]] == MESSAGES, "the messages' forms")
        need({"{:,}".format(b) for _, b, _ in d.sizes} == SIZE_BOUNDS, "the sizes' bounds")
        commands = {m for m, f in d.params.items() if f[:6] == d.types["Command"][1]}
        need(commands == host.COMMANDS and len(commands) == 12, "the commands")
        sets = {r[0]: set(re.findall(r"`([\w.]+)`", r[1])) | (commands if "12 commands" in r[1] else set())
                for r in d.rows[("Set", "Calls", "What it decides")]}
        need(sets == {"Bind call": {"session.bind"}, "Write calls": host.WRITE_CALLS, "Settling calls": host.SETTLING_CALLS},
             "the sets of calls")
        bounds = {}
        named = [(n, rows) for n, (_, rows) in d.types.items()] + [
            x for group in (d.params, d.results, d.pushes) for x in group.items()]
        for name, rows in named:
            for n, t, _ in rows:
                _, _, _, low, high = TYPE.match(t or "Empty").groups()
                if low:
                    bounds[name, n] = int(low), int(high) if high else None
                many, item, one = TYPE.match(t or "Empty").groups()[:3]
                need(not many or (many == "set") == (n in SET_FIELDS), "%s.%s: a set or a list" % (name, n))
                need((item or one) not in ("u8", "u16") and n not in NARROW or (item or one) == NARROW.get(n),
                     "%s.%s: its width" % (name, n))
        need(bounds == BOUNDS, "bounds: %s" % sorted(set(bounds.items()) ^ set(BOUNDS.items())))
        kinds = {int(k): fields for k, _, fields in d.rows[("Kind", "Token", "Fields")]}
        need(set(kinds) == set(TOKENS), "the token kinds")
        for kind, want in TOKENS.items():
            got = []
            for f in kinds[kind].strip("`").split(" ‖ "):
                m = re.match(r"([\w()\-]+(?: \w+)*)(?:\[(\d+)\]|: u(\d+))?(?: \((.*)\))?$", f)
                need(m, "a token's field: %s" % f)
                got.append((m.group(1), int(m.group(2)) if m.group(2) else int(m.group(3)) // 8 if m.group(3) else None))
                need(m.group(1) != "order" or m.group(4) == "1", "a read token's order")
                need(m.group(1) != "scope" or m.group(4) == "0 tree, 1 document", "a cursor's scope")
            need(got == want, "the fields of token kind %d" % kind)
        got = {" ".join(re.findall(r"`([\w.]+)`", m)): p for m, p in d.rows[("Method", "Position")]}
        need(got == POSITIONS, "the positions")
        charges = [
            ("A snapshot or commit, from its first message", "{stage:,}"),
            ("A head of the version in `snapshot.begin` or `commit.end`, listed or not", "{head}"),
            ("A `snapshot.part` or a `stream.part`", "{part}"),
            ("A snapshot's text", "Its UTF-8 bytes"),
            ("A `Run`", "{run}"), ("A `Node`", "{node}, and its name's bytes"),
            ("A `TextChange` of either variant", "{text change}, and an insert's UTF-8 bytes"),
            ("A `TreeChange`", "{tree change}, and the bytes of each name it has")]
        need(d.rows[("Entry", "Bytes")] == [[k, v.format_map(host.CHARGE)] for k, v in charges], "the staged sizes")
        token_tag = wire.TOKEN.decode().replace("\0", "\\0")
        need('SHA-256("' + token_tag + '" ‖ all before)[0..16]' in d.text, "the token domain")
        limits = {"message_bytes": MESSAGE_LIMIT, "request_bytes": host.MIB16, "part_bytes": host.KIB256,
                  "parts": host.MIB16 // host.KIB256, "assembly_ms": host.ASSEMBLY_MS,
                  "assemblies_bytes": 4 * host.MIB16, "window_min_bytes": MESSAGE_LIMIT}
        for k, n in limits.items():
            need(re.search(r"^\| `%s` \| `u\d+` \| %s \|$" % (k, format(n, ",")), d.text, re.M), "Limits." + k)
        need(all(v.strip() and "--runtime-dir" in v for _, v in d.rows[("Reason", "Remedy")]), "a reason without its remedy")
        need("the device or inode changed between checks. Leave the file in place." in d.text,
             "NameInUse: changed socket")
        remedies = [r for names, _ in d.rows[("Reason", "Remedy")] for r in re.findall(r"`(\w+)`", names)]
        need(sorted(remedies) == sorted(n for n, _, _ in d.types["EndpointReason"][1]), "a reason without its remedy")
        rows = d.rows[("#", "Choice", "Why")]
        need([r[0] for r in rows] == ["W%d" % i for i in range(1, len(rows) + 1)], "the choices' numbers")

    # -------------------------------------------------------------- a typed message
    def visit(self, form):
        def one(name, v):
            if name == "Version":
                check_version(v)
            elif name == "Receipt":
                check_receipt(v, self.codes, form)
                if v["state"] != "committed":
                    self.receipt_codes.add(v["state"]["rejected"]["code"])
            elif name in ("DocPart", "TextSlice"):
                need(all(r["len"] for r in v["runs"]), "an empty run")
                need(sum(r["len"] for r in v["runs"]) == len(v["text"]), "runs that do not cover their text")
        return one

    def struct(self, fields, v, name, form=1, root="result"):
        """Decodes the host's own message strictly, and checks its spelling: the tables' order."""
        out = Decoder(self.doc, seen=self.seen).struct(fields, v, "", name, root)
        walk_fields(out, self.doc, fields, name, self.visit(form))
        self.ordered(fields, v)
        return out

    def ordered(self, rows, v):
        names = [n for n, _, _ in rows]
        have = [names.index(k) for k, _ in v]
        need(have == sorted(have), "members out of the table's order")
        types = {n: t for n, t, _ in rows}
        for k, x in v:
            self.ordered_value(types[k], x)

    def ordered_value(self, t, v):
        many, item, one = TYPE.match(t).groups()[:3]
        if many:
            for x in v:
                self.ordered_value(item, x)
        elif one in self.doc.types:
            kind, rows = self.doc.types[one]
            if kind == "struct":
                self.ordered(rows, v)
            elif isinstance(v, Obj):
                self.ordered_value(dict((r[0], r[1]) for r in rows)[v[0][0]], v[0][1])

    def example(self, e):
        known = {"id", "class", "note", "store", "session", "connection", "before", "use", "limits", "send", "raw", "binary",
                 "size", "reply", "pushes", "close", "volatile", "pipe", "method", "http", "fill", "repeat", "form", "diff", "cause"}
        need(set(e) <= known and e.get("class") in ("host", "codec"), "its members: %s" % sorted(set(e) - known))
        e = filled(e)
        if e["class"] == "host":
            return self.replay(e)
        self.codec(e)

    def replay(self, e):
        need(not set(e) & {"pipe", "method", "form", "diff", "cause"}, "a host example types its own reply")
        play = Play(self, e)
        got, names = play.all(), ({}, {})
        for n in e.get("before", []):
            try:
                self.compare(filled(self.named(n)), play.actual[n], names)
            except Bad as b:
                raise Bad("before: %s: %s" % (n, b))
        self.compare(e, got, names)
        return got

    def compare(self, e, got, names):
        """The example against the model's exchange `got`. `names` are the chain's refs and judgments."""
        same = Same(got.method, *names, limits=e.get("limits", {}))
        need(("reply" in e) == (got.reply is not None), "its reply: the model has %s" % dump(node(got.reply))[:300])
        if "reply" in e:
            same.value(e["reply"], got.reply, "reply")
        same.value(e.get("pushes", []), got.pushes, "pushes")
        need(e.get("close") == got.close, "its close: the model has %s" % got.close)
        need(set(e.get("volatile", [])) == same.volatile and len(e.get("volatile", [])) == len(same.volatile),
             "its volatile paths: %s" % sorted(set(e.get("volatile", [])) ^ same.volatile))
        if "http" in e:
            need(e["http"] == {"status": got.http} and set(e) <= {"id", "class", "store", "limits", "http", "note"}, "its HTTP")
            self.http.add(got.http)
            return
        self.message(e, got.method, got.form)
        outcome = (got.reply or {}).get("result", {}).get("outcome")
        if isinstance(outcome, dict) and "receipt" in outcome:
            r = outcome["receipt"]
            if "detail" in r and int(r["op_count"]) <= host.OPS_PAGE:
                complete_receipt(r, got.form, self.ops)
        if got.params is not None:
            self.used.add(("call", got.method))
        if got.why:
            self.whys.add(got.why)
        if e.get("reply", {}).get("result") is not None:
            self.equals(got.text)
        self.assembly_after(got)

    def equals(self, raw):
        """The spellings of S2 §4.2 that a host must take as they are."""
        msg = parse_json(raw)
        plain = re.sub(r'"(?:[^"\\]|\\.)*"', '""', raw)
        self.equal |= {name for name, ok in (
            ("surrogate pair", re.search(r"\\u[dD][89abAB]..\\u[dD][c-fC-F]..", raw)),
            ("whitespace", re.search(r"\s", plain)),
            ("member order", [k for k, _ in msg] != sorted([k for k, _ in msg], key=["jsonrpc", "id", "method", "params"].index)),
            ("equivalent escapes", re.search(r"\\u00[2-7]|\\/", raw)),
            ("no normalization", unicodedata.normalize("NFC", dump(msg)) != dump(msg))) if ok}

    def assembly_after(self, got):
        """The "Assembly" column, against what the model did."""
        if got.error is None or got.before is None:
            return
        says = self.doc.after[got.error][1]
        finish = got.method in ("write.finish", "frontier.finish")
        at = re.search(r"gone at (.*)", says)
        gone = says == "gone" or bool(finish and at and ("a `finish`" in at.group(1) or "`%s`" % got.method in at.group(1)))
        if finish and got.error in ("UnknownUpload", "InvalidParams") and got.after is got.before:
            gone = False  # a finish that did not find it
        need((got.after is None) == gone, "%s: the document says the assembly is %s" % (got.error, says))
        self.used.add(("assembly", got.error))

    # -------------------------------------------------------------- what any example's messages satisfy
    def message(self, e, method, form):
        """The envelope, the types, the errors and the close of what the host sent."""
        close, r = e.get("close"), e.get("reply")
        if close is not None:
            need(set(close) == {"code", "reason"} and type(close["code"]) is int, "its close")
            need(self.closes.get(close["reason"], 1001) == close["code"] and (close["reason"] in self.closes or close["reason"] == ""),
                 "its close code")
            if close["reason"]:
                self.carried.add((close["reason"], "close"))
        if r is not None:
            got = node(r)
            need(len(dump(got).encode()) <= MESSAGE_LIMIT, "a message over 2 MiB")
            need([k for k, _ in got] == ["jsonrpc", "id", "error" if "error" in r else "result"] and r["jsonrpc"] == "2.0",
                 "the reply's envelope")
            if "error" in r:
                self.error(e, got.get("error")[0], method)
            else:
                need(method in self.doc.results, "a result without its method")
                name = self.doc.shared.get(method, method)
                self.struct(self.doc.results[method], got.get("result")[0], name, form)
                self.used.add(("result", method))
        for p in e.get("pushes", []):
            self.push(p)

    def error(self, e, err, method):
        need([k for k, _ in err] == ["code", "message", "data"], "the error's members")
        data = err.get("data")[0]
        need([k for k, _ in data] == ["code", "detail"], "the error's data")
        code, number = data.get("code")[0], err.get("code")[0]
        need(code == err.get("message")[0] and code in self.doc.errors, "the error's code")
        ways, want, detail = self.doc.errors[code]
        need("error" in ways and isinstance(number, wire.Num) and number == str(want), "%s: its number" % code)
        self.carried.add((code, "error"))
        need(detail, "%s: its detail" % code)
        out = self.struct(self.doc.types[detail][1], data.get("detail")[0], detail, root="detail")
        if code == "InvalidParams":
            self.rules.add(out["rule"])
        if code in FATAL:
            need((out.get("outcome") == "unknown") == (method in host.SETTLING_CALLS), "%s: its outcome" % code)
            need(e.get("close") == {"code": 1011, "reason": code}, "%s: its close" % code)
        elif code == "StoreStopped":
            need(out["cause"] in FATAL and e.get("close") == {"code": 1011, "reason": out["cause"]}, "StoreStopped: its cause")
        else:
            need(("close" in ways) == (e.get("close") is not None), "%s: its close" % code)

    def push(self, p):
        got = node(p)
        need(len(dump(got).encode()) <= MESSAGE_LIMIT, "a message over 2 MiB")
        need([k for k, _ in got] == ["jsonrpc", "method", "params"] and p["jsonrpc"] == "2.0", "a push's envelope")
        name = p["method"]
        need(name in self.doc.pushes, "the push %s" % name)
        if name == "stream.reset":
            code = p["params"]["code"]
            need(code in self.doc.errors and "reset" in self.doc.errors[code][0], "a reset with %s" % code)
            self.carried.add((code, "reset"))
        self.struct(self.doc.pushes[name], got.get("params")[0], name, root="params")
        self.used.add(("push", name))

    # -------------------------------------------------------------- the examples that no fixture can give
    def codec(self, e):
        need(not set(e) & {"store", "before", "use", "limits", "connection", "volatile", "raw", "binary", "size"},
             "a codec example is not replayed")
        new = e.get("session") == "new"
        need(new == (e.get("send", {}).get("method") == "hello") and (new or "session" not in e), "only a hello is before the session")
        need(e.get("form", "entry") == "entry" and ("form" not in e or "method" in e), "its form")
        if "pipe" in e:
            need(set(e) <= {"id", "class", "note", "pipe"}, "its members")
            return self.pipe(e["pipe"])
        need("http" not in e, "a refused upgrade can be replayed")
        method = e.get("method")
        diff = e.get("reply", {}).get("error", {}).get("message") == "BuilderDefect"
        need(e.get("diff") is True if diff else "diff" not in e, "BuilderDefect: test host with diff enabled")
        need(("cause" in e) == ("reply" not in e), "the cause of its Close")
        if "send" in e:
            need(method is None, "its method twice")
            try:
                id_, method, params = steps(self.doc, dump(node(e["send"])), not new, seen=self.calls, diff=diff)
            except Answer as a:
                raise Bad("its call is refused: %s %s" % (a.code, a.detail))
            need(e.get("reply", {}).get("id") == id_, "the reply's ID")
            self.used.add(("call", method))
            if "digest" in params and method in host.COMMANDS | {"entry.submit"}:
                need(wire.request_digest(wire.request_bytes(method, params)) == params["digest"], "its digest")
        else:
            need("reply" not in e or (method and "result" in e["reply"] and e["reply"].get("id") == "c1"), "its method")
            need("reply" in e or ("close" in e and method is None), "its reply")
        self.message(e, method, 2 if e.get("form") == "entry" else 1)
        if "cause" in e:
            need(e["cause"] in ENVIRONMENT and None in ENVIRONMENT[e["cause"]][0]
                 and e["close"]["reason"] == ENVIRONMENT[e["cause"]][1], "the cause of its Close")
        if "send" in e and "error" in e["reply"]:
            self.otherwise_legal(e, method)
        r = e.get("reply", {}).get("result", {}).get("outcome")
        if isinstance(r, dict) and "receipt" in r:
            if r["receipt"]["detail_tag"] in (4, 16):
                host.model(e["id"].startswith("receipt.s1."), "overlap or conflict bytes outside S1's vectors")
            if e["id"].startswith("receipt."):
                self.named_receipt(e["id"][8:], r["receipt"])

    def otherwise_legal(self, e, method):
        """Check the method and Close, then the prerequisites the fixtures can show."""
        code = e["reply"]["error"]["message"]
        allowed, close = ENVIRONMENT.get(code, ((), None))
        need(method in allowed, "%s: its call" % code)
        if code == "StoreStopped":
            close = e["reply"]["error"]["data"]["detail"]["cause"]
        need(e.get("close", {}).get("reason") == close, "%s: its close" % code)
        if code == "BuilderDefect":
            p = e["send"]["params"]
            need("whole" in p["input"], "BuilderDefect: a whole edit")
            # Use the known live document and base. Only the diff input and its digest differ.
            original = self.named("doc.edit")["send"]["params"]
            need(dict(p, input=original["input"], digest=original["digest"]) == original, "BuilderDefect: its base")
            return
        if code == "OpenFailed":
            need(e["send"] == self.named("hello")["send"], "OpenFailed: a hello that is right otherwise")
            return
        if method == "write.finish":
            same = self.named("fatal.StoreIo")["send"]["params"]
            need(e["send"]["params"] == {"upload_id": 1, **{k: same[k] for k in ("creating_key", "request_id", "digest")}},
                 "not the request of fatal.StoreIo")
            return
        key = e["send"]["params"].get("creating_key") or self.keys["D2"]
        store = [n for n, s in self.data["stores"].items() if s["bound_author"] and self.keys[s["host_key"]] == key]
        need(store, "no store with its key")
        got = Play(self, {"id": e["id"], "class": "host", "store": store[0], "send": e["send"]}).all()
        need(got.error is None, "without %s the model answers %s" % (code, got.error))
        receipt = got.reply["result"].get("outcome", {}).get("receipt") if method in host.SETTLING_CALLS else None
        need(not receipt or receipt["state"] == "committed", "without %s it is rejected" % code)
        if code in ("SignRefused", "DeviceKeyUnavailable"):
            need(receipt and receipt["ops"], "%s: no op to sign" % code)

    def named_receipt(self, name, r):
        """A receipt that S1's vectors give, or the one for the code in its ID."""
        need(r["repo"] == self.store("store_S").repo.hex() and r["creating_key"] in self.known, "its repository or key")
        for case in self.vectors["S1"]["core"] + self.vectors["S1"]["extra"]:
            if name == "s1." + case["name"]:
                i = case["inputs"]
                state = "committed" if i["state"] == 1 else i["code"]
                have = r["state"] if r["state"] == "committed" else r["state"]["rejected"]["code"]
                need((r["creating_key"], r["request_id"], r["digest"], have, r["detail_tag"], r["fingerprint"],
                      base64.b64decode(r["detail"]).hex()) == (
                    i["creating_key"], i["request_id"], i["digest"], state, i["detail_tag"], case["fingerprint"],
                    case.get("detail_hex", "")), "not S1's vector")
                return
        if name != "wide-detail":
            need(r["state"] != "committed" and r["state"]["rejected"]["code"] == name, "not the receipt it is named for")

    def pipe(self, line):
        got = node(line)
        out = Decoder(self.doc, seen=self.seen).value("PipeLine", got, "line")
        self.ordered_value("PipeLine", got)
        if not isinstance(out["event"], dict):
            return
        f = out["event"]["failed"]
        need(f["code"] in self.doc.start, "the start code %s" % f["code"])
        want = {"found"} if f["code"] == "SchemaUnsupported" else set()
        if f["code"] == "EndpointRefused":
            io = f["detail"].get("reason") == "Io"
            want = {"path", "reason", "errno"} if io else {"path", "reason"}
        need(set(f["detail"]) == want, "its detail: %s" % sorted(want))
        if "path" in want:
            path = base64.b64decode(f["detail"]["path"])
            need(path.startswith(b"/") and (len(path) > 103) == (f["detail"]["reason"] == "TooLong"), "its path's length")
            if f["detail"]["reason"] in ("TooLong", "NameInUse"):
                need(re.search(rb"/[0-9a-f]{32}\Z", path) and b"\0" not in path, "its socket name")
        self.carried.add((f["code"], "pipe"))

    # -------------------------------------------------------------- the codec examples that belong together
    def pages(self):
        for name, check in (("the grants of every kind", self.grant_kinds), ("receipt pages", self.detail_pages),
                            ("the pages of a version", self.split_pages), ("the alias pages", self.alias_pages),
                            ("the host's own key", self.host_key), ("the default authors", self.default_authors)):
            try:
                check()
            except host.Unmodelled:
                raise
            except (Bad, Fault) as b:
                raise Bad("%s: %s" % (name, b))

    def result(self, name):
        return filled(self.named(name))["reply"]["result"]

    def sent(self, name):
        _, method, params = steps(self.doc, dump(node(filled(self.named(name))["send"])), True)
        return method, params

    def detail_pages(self):
        """Match codec pages by request and receipt, independent of example names."""
        pages, receipts = {}, []
        key = lambda p: (p["request_id"], p["digest"], p["fingerprint"])
        for e in self.by_id.values():
            if e["class"] != "codec":
                continue
            result = filled(e).get("reply", {}).get("result", {})
            if "content" in result:
                need(e.get("send", {}).get("method") == "request.detail", "unbound receipt page")
                _, p = self.sent(e["id"])
                at = key(p), p["section"], int(p["page"])
                need(at not in pages, "duplicate receipt page")
                pages[at] = result["content"]
            outcome = result.get("outcome")
            if isinstance(outcome, dict) and "receipt" in outcome:
                r = outcome["receipt"]
                receipts.append((r, 2 if e.get("form") == "entry" else 1))
        for r, form in receipts:
            ops = list(r["ops"])
            raw = bytearray(base64.b64decode(r.get("detail", "")))
            for section, field, total, width, out in (
                    (1, "ops", int(r["op_count"]), host.OPS_PAGE, ops),
                    (2, "detail", int(r["detail_bytes"]), host.DETAIL_PAGE, raw)):
                for start in range(len(out), total, width):
                    page = pages.pop((key(r), section, start // width), {})
                    need(field in page, "missing receipt pages")
                    data = page[field] if section == 1 else base64.b64decode(page[field])
                    need(len(data) == min(width, total - start), "receipt page length")
                    out.extend(data)
            complete_receipt(dict(r, ops=ops, detail=host.b64(raw)), form, self.ops)
        need(not pages, "unmatched receipt pages")

    SPLITS = (("parts", ["view.get.page-1", "view.get.page-2"]), ("parts", ["view.checkout.page-1", "view.checkout.page-2"]),
              ("rows", ["history.list.fragment-1", "history.list.fragment-2"]))

    def split_pages(self):
        """The pages joined are what the model gives in one, and each `next` is the place of what follows."""
        for member, names in self.SPLITS:
            method, first = self.sent(names[0])
            h = self.store("store_S")
            whole = h.call(method, dict(first))
            empty = [part for part in whole[member] if member == "parts" and
                     not part.get("tree") and not part.get("doc", {}).get("text")]
            units = self.units(h, method, whole[member])
            done = 0
            for i, name in enumerate(names):
                m, p = self.sent(name)
                page = self.result(name)
                same = Same()
                same.value(page["version"], whole["version"], "version")
                rest = {k: v for k, v in p.items() if k not in ("at", "page")}
                need(m == method and rest == {k: v for k, v in first.items() if k not in ("at", "page")}, "%s: its call" % name)
                if i:
                    need(p["at"] == {"frontier": page["version"]["heads"]} and p["page"] == follows, "%s: its call" % name)  # noqa: F821
                if member == "parts":
                    for part in page[member]:
                        if not part.get("tree") and not part.get("doc", {}).get("text"):
                            need(part in empty, "an empty view part repeated or outside the scope")
                            empty.remove(part)
                        need(any(("tree" in part and "tree" in x) or
                                 ("doc" in part and "doc" in x and part["doc"]["doc"] == x["doc"]["doc"])
                                 for x in whole[member]), "a view part outside its scope")
                got = self.units(h, method, page[member])
                want = units[done:done + len(got)]
                need([u for u, _ in got] == [u for u, _ in want] and got, "%s: its content" % name)
                done += len(got)
                need(("next" in page) == (done < len(units)), "%s: its end" % name)
                follows = page.get("next")
                if "next" in page and member == "parts":
                    fp = bytes.fromhex(page["version"]["fingerprint"])
                    host.model(units[done][1] is not None, "a cut before an empty tree")
                    need(follows == host.token(2, h.query(method, p) + fp + b"\x01" + units[done][1]), "%s: its next" % name)
            need(not empty, "a missing empty view part")
            need(done == len(units), "%s: the last page" % names[-1])
            if member == "rows":
                rows = [self.result(n)["rows"] for n in names]
                need([[r["more"] for r in x] for x in rows] == [[True], [False]], "a fragment's more")
                need(rows[0][0]["received_ms_local"] == rows[1][0]["received_ms_local"] != "0", "a fragment's time")
                Same().value(self.result(names[1]), h.call(*self.sent(names[1])), "history continuation")

    @staticmethod
    def units(h, method, rows):
        """What a page is made of, in its smallest pieces: [(piece, its position)]."""
        out = []
        for r in rows:
            if method == "history.list":
                (kind, p), = r["payload"].items()
                o = h.ledger.ops[bytes.fromhex(r["op_id"])]
                model = h.history_row(o)
                need({**model, "received_ms_local": 0, "parents": 0, "auth_deps": 0, "payload": 0, "more": 0} == {
                    **r, "received_ms_local": 0, "parents": 0, "auth_deps": 0, "payload": 0, "more": 0}, "a row's fixed fields")
                need(kind in model["payload"] and all(p[k] == model["payload"][kind][k] for k in p if k != "text"), "a row's payload")
                need(any(d[k] for d, k in host.fields_of(r)), "an empty history fragment")
                # The replay of the continuation judges its position.
                for field, (d, k) in enumerate(host.fields_of(r)):
                    out.extend(((r["op_id"], field, x), None) for x in d[k])
            elif "tree" in r:
                if not r["tree"]:
                    out.append((("empty tree",), None))
                out += [(("node", dump(node(n))), b"\0" + bytes.fromhex(n["id"])) for n in r["tree"]]
            else:
                d = r["doc"]
                if not d["text"]:
                    out.append((("empty doc", d["doc"]), b"\x01" + bytes.fromhex(d["doc"]) + u32(0)))
                runs = [(u["op"], u["offset"] + k, u["author"]) for u in d.get("runs", []) for k in range(u["len"])]
                need("runs" not in d or len(runs) == len(d["text"]), "a document's runs")
                offset = sum(1 for (k, *_), _ in out if k == d["doc"])
                for k, c in enumerate(d["text"]):
                    out.append(((d["doc"], c, runs[k] if runs else None), b"\x01" + bytes.fromhex(d["doc"]) + u32(offset + k)))
        return out

    def store(self, name):
        h = Host(self.doc, self.codes, self.data["fixture"], self.data["stores"][name], self.bodies, self.keys, {})
        h.hello({"required_capabilities": []})
        return h

    def alias_pages(self):
        pages = ["branch.alias.list.page-1", "branch.alias.list.page-2"]
        rows, open_ = [], False
        for name in pages:
            for r in self.result(name)["aliases"]:
                need(not (open_ or r["more"]) or r["name"], "an empty alias fragment")
                if open_:
                    need(rows[-1][1] == r["branch"] and r["name"], "%s: a fragment" % name)
                    rows[-1] = rows[-1][0] + r["name"], r["branch"]
                else:
                    rows.append((r["name"], r["branch"]))
                open_ = r["more"]
        need(not open_ and rows == sorted(rows, key=lambda x: x[0].encode()), "its rows")
        table = host.sha(b"".join(wire.lp(n.encode()) + bytes.fromhex(b) for n, b in rows))
        need(table.hex() == self.vectors["P5"]["alias_fingerprints"]["F2"]["fingerprint"], "not P5's table F2")
        first = self.result(pages[0])
        last = len(first["aliases"]) - 1
        need(first["aliases"][last]["more"] and "next" not in self.result(pages[1]), "where they are cut")
        need(self.sent(pages[1])[1] == {"page": first["next"]} and self.sent(pages[0])[1] == {}, "its calls")
        h = self.store("store_S")
        h.aliases = {n: bytes.fromhex(b) for n, b in rows}
        need(h.call(*self.sent(pages[1])) == self.result(pages[1]), "its next")

    def grant_kinds(self):
        """The rows encoded again are ops with those IDs, and a ledger of them answers the same."""
        h = self.store("store_0")
        h.clock = True
        method, p = self.sent("identity.grants.kinds")
        want = self.result("identity.grants.kinds")
        for r in want["rows"]:
            h.ledger.admit([encode_grant(h.repo, r)])
            need(next(reversed(h.ledger.ops)).hex() == r["op_id"], "a row's op_id")
        self.ops.update(h.ledger.ops)
        same = Same()
        same.value(want, h.call(method, p), "result")

    def host_key(self):
        """The host's private key is in no public file, so this proof is a placeholder."""
        s = self.data["stores"]["store_S"]
        key = self.keys[s["host_key"]]
        need(self.sent("session.bind.host-key")[1] == {"key": key, "signature": base64.b64encode(bytes(64)).decode()}, "its call")
        need(self.result("session.bind.host-key") == {"key": key, "author": self.store("store_S").bound_author()}, "its answer")

    def default_authors(self):
        """The author in the model's hello on each store, against the one that P5's generator gives there."""
        for name, s in self.data["stores"].items():
            want = s["bound_author"] and s["bound_author"].encode().ljust(32, b"\0").hex()
            hello = self.store(name).hello({"required_capabilities": []})
            need(hello.get("author") == want, "%s binds %s" % (name, hello.get("author")))
        need(self.data["stores"]["store_S1"]["bound_author"] == "P", "g1 names P beside an external editor (D121)")

    # -------------------------------------------------------------- the coverage
    def coverage(self):
        d = self.doc
        miss = [("call", m) for m in d.params if ("call", m) not in self.used]
        miss += [("result", m) for m in d.results if ("result", m) not in self.used]
        miss += [("push", m) for m in d.pushes if ("push", m) not in self.used]
        miss += [(c, w) for c, (ways, _, _) in d.errors.items() for w in ways if (c, w) not in self.carried]
        miss += [(c, "pipe") for c in d.start if (c, "pipe") not in self.carried]
        miss += [("receipt", c) for c in self.codes if c not in self.receipt_codes]
        miss += [("rule", r) for r, _, _ in d.types["ParamRule"][1] if r not in self.rules]
        miss += [("S2 §4.2", r) for r in REFUSALS if r not in self.whys] + [("S2 §4.2", r) for r in EQUALS if r not in self.equal]
        miss += [("http", s) for s in (400, 503) if s not in self.http]
        miss += [("assembly", c) for c in d.errors if c.startswith("AssemblyBroken") and ("assembly", c) not in self.used]
        need(not miss, "no example of: %s" % miss)
        # Every form the host can write: each variant, and each optional member both there and not.
        reach, params = set(), set()

        def types(fields, into):
            for _, t, _ in fields:
                m = TYPE.match(t or "Empty")
                name = m.group(2) or m.group(3)
                if name in d.types and name not in into:
                    into.add(name)
                    types(d.types[name][1], into)

        for fields in list(d.results.values()) + list(d.pushes.values()):
            types(fields, reach)
        for _, _, detail in d.errors.values():
            if detail:
                reach.add(detail)
                types(d.types[detail][1], reach)
        reach.add("PipeLine")
        types(d.types["PipeLine"][1], reach)
        for fields in d.params.values():
            types(fields, params)
        miss = ["a call's %s.%s %s" % (name, n, "present" if x else "absent")
                for name, rows in [(n, d.types[n][1]) for n in params if d.types[n][0] == "struct"] + list(d.params.items())
                for n, _, optional in rows if optional for x in (True, False) if (name, n, x) not in self.calls]
        for name in sorted(reach):
            kind, rows = d.types[name]
            for n, _, optional in rows:
                if kind == "choice" and name != "ParamRule" and (name, n) not in self.seen:
                    miss.append("%s.%s" % (name, n))
                if kind == "struct" and optional:
                    miss += ["%s.%s %s" % (name, n, "present" if x else "absent")
                             for x in (True, False) if (name, n, x) not in self.seen]
        for group in (d.results, d.pushes):
            for m, fields in group.items():
                m = d.shared.get(m, m)
                miss += ["%s: %s %s" % (m, n, "present" if x else "absent") for n, _, optional in fields if optional
                         for x in (True, False) if (m, n, x) not in self.seen]
        need(not miss, "forms with no example: %s" % miss)
        used = reach | params | set(d.shared.values()) | {"Empty", "Command", "PipeLine"}
        need(set(d.types) <= used, "types nothing uses: %s" % sorted(set(d.types) - used))

    # -------------------------------------------------------------- the sizes
    def widest(self):
        d = self.doc
        call = "c" * 128
        u16m, u32m, u64m = 65535, 4294967295, str(2 ** 64 - 1)
        h32, h16 = "f" * 64, "f" * 32
        token = lambda raw: base64.b64encode(bytes(raw)).decode()
        page = lambda position: token(2 + 65 + position + 16)
        heads = [("%064x" % i) for i in range(64)]
        version = {"count": 64, "fingerprint": h32, "frontier_ref": h16, "heads": heads}
        ref = {"frontier_ref": h16}
        msg = lambda m, p: width(node({"jsonrpc": "2.0", "id": call, "method": m, "params": p}))
        push = lambda m, p: width(node({"jsonrpc": "2.0", "method": m, "params": p}))
        res = lambda r: width(node({"jsonrpc": "2.0", "id": call, "result": r}))

        def checked(m, p, exact=True):
            text = dump(node({"jsonrpc": "2.0", "id": call, "method": m, "params": p}))
            steps(d, text, True)
            names = [n for n, _, _ in d.params[m]]
            need(not exact or list(p) == names, "%s: the widest call leaves a field out" % m)
            return msg(m, p)

        out = {}
        out["stream_part"] = push("stream.part", {"subscription": u32m, "message": u64m, "part": u32m, "content": {
            "text": [{"insert": {"pos": u32m, "op": h32, "offset": u32m, "len": u32m, "author": h32, "text": ""}}]}})
        out["snapshot_part"] = push("snapshot.part", {"subscription": u32m, "message": u64m, "part": u32m, "content": {
            "text": {"text": "", "runs": [{"op": h32, "offset": u32m, "len": u32m, "author": h32}]}}})
        for m in ("view.get", "view.checkout"):
            docs = ["0" * 64]
            out[m.replace(".", "_")] = checked(m, {"branch": h16, "at": ref, "scope": {"docs": docs},
                                                   "page": page(37)}) - width(node(docs))
        out["tree_resolve"] = checked("tree.resolve", {"branch": h16, "at": ref, "root": "trash", "components": [],
                                                       "page": page(36)}) - 2
        out["tree_list"] = checked("tree.list", {"branch": h16, "at": ref, "parent": h32, "page": page(288)})
        out["history_list"] = checked("history.list", {"branch": h16, "at": ref, "doc": h32, "filter": {
            "author": h32, "intent": h16}, "page": page(45)})
        out["anchor_list"] = checked("anchor.list", {"branch": h16, "at": ref, "name": "\1" * 255, "page": page(40)})
        out["identity_grants"] = checked("identity.grants", {"at": ref, "grantee": h32, "page": page(45)})
        out["alias_list"] = checked("branch.alias.list", {"page": token(2 + 44 + 16)})
        out["request_detail"] = checked("request.detail", {"request_id": h16, "digest": h32, "fingerprint": h32,
                                                           "section": 2, "page": u64m})
        out["request_missing"] = checked("request.missing", {"request_id": h16, "digest": h32, "judgment": h16,
                                                             "page": u32m})
        out["frontier_heads"] = checked("frontier.heads", {"frontier_ref": h16, "page": u32m})
        docs = ["%064x" % i for i in range(30000)]
        out["docs"] = width(node(docs))
        need(checked("view.get", {"branch": h16, "at": ref, "scope": {"docs": docs}, "page": page(37)}) <= MESSAGE_LIMIT,
             "the widest continuation is over 2 MiB")
        entry = {"op": h32, "new": False}
        receipt = {"repo": h32, "creating_key": h32, "request_id": h16, "digest": h32, "state": "committed",
                   "op_count": u64m, "detail_tag": u16m, "detail_bytes": u64m, "fingerprint": h32,
                   "ops": [entry] * 1024, "detail": token(65536)}
        full = {"outcome": {"receipt": receipt}, "next_base": {"version": version}}
        self.fields_of("WriteAnswer", full)
        self.fields_of("Receipt", receipt)
        out["receipt"] = res(full)
        refused = dict(receipt, ops=[], state={"rejected": {"code": max(self.codes, key=len),
                                                            "failing": {"index": u32m, "op": h32}}})
        need(res({"outcome": {"receipt": refused}}) < out["receipt"], "a rejected receipt is wider")
        out["detail_ops"] = res({"content": {"ops": [entry] * 1024}})
        need(res({"content": {"detail": token(65536)}}) < 262144, "a detail page")
        # The answer to one call has that call's ID, so the widest is a maximum over the ID's length.
        call0, answer0 = msg("view.inclusion", {"branch": h16, "at": "tip", "ops": []}), res({"version": version, "answers": []})
        one = width(node({"state": "committed_after", "visible": False})) + 1
        out["inclusion"] = max(answer0 - 128 + n + (MESSAGE_LIMIT - (call0 - 128 + n) + 1) // 67 * one - 1 for n in range(1, 129))
        row = {"id": h32, "name": "\1" * 255, "message": "\0" * 16384, "frontier": version}
        self.fields_of("AnchorRow", row)
        out["anchor_row"] = res({"version": version, "anchors": [row], "next": page(40)})
        grant = {"grantee": h32, "authors": [], "main": False, "proposals": {"list": []}, "caps": 31,
                 "lease_term": u64m, "enrolment": h32, "label": "\0" * 128}
        self.fields_of("Grant", grant)
        row = {"op_id": h32, "signer": h32, "intent": h16, "parents": [], "auth_deps": [], "payload": {"grant": grant},
               "more": False}
        self.fields_of("GrantRow", row)
        out["grant_fragment"] = width(node(row))
        row = {"op_id": h32, "branch": h16, "author": h32, "signer": h32, "grant": h32, "intent": h16,
               "received_ms_local": u64m, "parents": [], "auth_deps": [], "payload": {"undo": {
                   "target_author": h32, "target_intent": h16}}, "more": False}
        self.fields_of("HistoryRow", row)
        out["history_fragment"] = width(node(row))
        detail = {"branch": h16, "version": version, "parent": h32, "component": u32m, "name": "\1" * 255,
                  "candidates": [], "next": page(36)}
        self.fields_of("AmbiguousDetail", detail)
        out["ambiguous"] = width(node({"jsonrpc": "2.0", "id": call, "error": {"code": -32000, "message": "AmbiguousPath",
                                      "data": {"code": "AmbiguousPath", "detail": detail}}}))
        return out

    def fields_of(self, name, v):
        names = [n for n, _, _ in self.doc.types[name][1]]
        need(list(v) == names, "%s: the widest case has %s, the table %s" % (name, list(v), names))

    def sizes(self):
        got = self.widest()
        need(len(self.doc.sizes) == len(got), "the sizes table")
        for (case, bound, says), (key, n) in zip(self.doc.sizes, got.items()):
            need(n <= bound, "%s: %d is over %d" % (case, n, bound))
            need(says == "{:,}".format(n), "%s: the table says %s, the widest is %s" % (case, says, "{:,}".format(n)))
        # Splitting 1,048,000 U+0000 over three messages leaves this much room beside the widest share.
        need(MESSAGE_LIMIT - 6 * -(-1048000 // 3) == 1148, "the room beside a run's text")


# Codec faults only. Each row gives its possible calls and the Close reason, if any.
# None as a call means an idle connection. Queued jobs close with the reported cause.
JOBS = host.SETTLING_CALLS | host.READS | {"repo.status", "request.status", "request.detail", "branch.alias.list",
                                         "branch.alias.resolve", "stream.open", "stream.resume"}
ENVIRONMENT = {
    "ClockUnavailable": (host.COMMANDS, None),
    "SignRefused": (host.COMMANDS - host.ALIAS_COMMANDS, None),
    "DeviceKeyUnavailable": (host.COMMANDS - host.ALIAS_COMMANDS, None),
    "BuilderDefect": ({"doc.edit"}, None),
    "CursorInvalid:Evicted": ({"stream.resume"}, None),
    "StoreCorrupt": (JOBS | {None}, "StoreCorrupt"),
    "StoreIo": (JOBS | {None}, "StoreIo"),
    "CounterOverflow": (host.SETTLING_CALLS | {None}, "CounterOverflow"),
    "StoreStopped": (JOBS, None),
    "in-flight": ({None}, "DuplicateCallId"),
    "stop": ({None}, ""),
    "OpenFailed": ({"hello"}, "OpenFailed"),
}
# What ends an open store. `OpenFailed` refuses one that never opened.
FATAL = {c for c, (_, reason) in ENVIRONMENT.items() if c == reason} - {"OpenFailed"}


def encode_grant(repo, r):
    """A row of identity.grants as its op's body (B5 §A.4, §A.6)."""
    h = bytes.fromhex
    (kind, p), = r["payload"].items()
    head = (u16(1) + repo + b"\0" + host.MAIN + h(r["signer"]) + host.ROOT + b"\0" + h(r["intent"])
            + host.set32([h(x) for x in r["parents"]]) + host.set32([h(x) for x in r["auth_deps"]]))
    if kind == "revocation":
        return head + bytes([host.REVOCATION]) + h(p["grant"]) + bytes([("revoked", "lease_expired").index(p["reason"]) + 1])
    kinds = {v: k for k, v in host.ACTOR_KINDS.items()}
    body = h(p["grantee"]) + u32(len(p["authors"])) + b"".join(
        h(a["actor"]) + bytes([kinds[a["kind"]]]) + string(a["label"]) for a in p["authors"]) + bytes([p["main"]])
    scope = p["proposals"]
    body += {"none": b"\0", "any": b"\1"}[scope] if isinstance(scope, str) else (
        b"\2" + u32(len(scope["list"])) + b"".join(map(h, scope["list"])))
    body += u16(p["caps"]) + u64(int(p["lease_term"])) + (b"\1" + h(p["enrolment"]) if "enrolment" in p else b"\0")
    return head + bytes([host.GRANT]) + body + string(p["label"])


def read(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def load():
    return [read(DOC), read(S2), read(CODE_RS), json.loads(read(EXAMPLES)), {n: json.loads(read(p)) for n, p in VECTORS.items()},
            read(S2.replace("2-s2.md", "2-s1.md")), read(S2.replace("2-s2.md", "2-p6.md"))]


def run(inputs):
    r = Run(*inputs)
    r.all()
    return r


def main():
    inputs = load()
    what = sys.argv[1:]
    need(what in ([], ["--sizes"], ["--controls"], ["--sweep"]), "usage: check.py [--sizes | --controls | --sweep]")
    if what == ["--sizes"]:
        for k, n in Run(*inputs).widest().items():
            print("%-18s %s" % (k, "{:,}".format(n)))
        return
    r = run(inputs)
    count = [sum(e["class"] == c for e in inputs[3]["examples"]) for c in ("host", "codec")]
    print("%d methods, %d error codes, %d recorded codes, %d examples replayed, %d typed: ok" % (
        len(r.doc.params), len(r.doc.errors), len(r.codes), *count))
    if what:
        import controls
        (controls.controls if what == ["--controls"] else controls.sweep)(inputs)


if __name__ == "__main__":
    try:
        main()
    except Bad as b:
        sys.exit("check.py: %s" % b)
