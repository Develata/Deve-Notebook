#!/usr/bin/env python3
"""Writes examples.json, the examples of the P6 wire document (docs/work/2-p6-wire.md).

Standard library only. The commands, the stores and the op bodies come from P5's vector script, the
receipts from S1's, the frames and the session proof from B5's and S2's JSON. Nothing is signed here.

    gen.py            write examples.json
    gen.py --check    compare it with what is there
"""

import base64
import hashlib
import importlib.util
import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
RESEARCH = os.path.normpath(os.path.join(HERE, "..", ".."))
OUT = os.path.join(HERE, "examples.json")


def module(name, *path):
    spec = importlib.util.spec_from_file_location(name, os.path.join(RESEARCH, *path))
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


sys.dont_write_bytecode = True
p5 = module("p5_vectors", "2026-12-15-p5-vectors", "gen_vectors.py")
s1 = module("s1_records", "2026-12-05-s1-record-vectors", "gen_record_vectors.py")


def load(*path):
    with open(os.path.join(RESEARCH, *path), encoding="utf-8") as f:
        return json.load(f)


B5 = load("2026-11-24-b5-vectors", "vectors.json")
S2 = load("2026-12-02-s2-vectors", "vectors.json")
P5 = load("2026-12-15-p5-vectors", "vectors.json")
S1 = load("2026-12-05-s1-record-vectors", "vectors.json")

h = bytes.fromhex
KEY = {n: h(v) for n, v in B5["keys"].items()}
REPO = h(B5["repos"]["R1"])
MAIN_ID = bytes(16)
BODIES = {n: h(o["body"]) for n, o in B5["ops"].items()}
BODIES.update({n: h(P5["p5_fixture_ops"][n]["body"]) for n in ("gH", "gU")})
LG = p5.Ledger(BODIES)
OID = LG.id
P = p5.actor("P")
INSTANCE = b"/srv/deve/store"
GENERATION = bytes([0x47]) * 16
ROOT_ACTOR = bytes(32)
CHALLENGE = b"\x11" * 32
SNAPSHOT_BYTES, READ_DEADLINE_MS = 67108864, 30000
sha = lambda b: hashlib.sha256(b).digest()
b64 = lambda b: base64.b64encode(b).decode()
u16, u32, u64, lp = p5.u16, p5.u32, p5.u64, p5.blob
NAMES = {"ROOT": bytes(32), "TRASH": b"\xff" * 32, "MAIN": bytes(16), "B": b"\x42" * 16, "C": b"\x43" * 16}
ROOT, TRASH, MAIN = "00" * 32, "ff" * 32, "00" * 16


def frame(name):
    """A signed frame: u32 body_len ‖ body ‖ signature."""
    o = B5["ops"][name]
    return lp(h(o["body"])) + h(o["signature"])


# ------------------------------------------------------------------ the parts of a message
def call(method, params, id_="c1"):
    return {"jsonrpc": "2.0", "id": id_, "method": method, "params": params}


def result(r, id_="c1"):
    return {"jsonrpc": "2.0", "id": id_, "result": r}


NUMBERS = {"ParseError": -32700, "InvalidRequest": -32600, "MethodNotFound": -32601, "InvalidParams": -32602,
           "SplicesOutOfOrder": -32602, "AliasReserved": -32602}


def error(code, detail=None, id_="c1"):
    return {"jsonrpc": "2.0", "id": id_, "error": {"code": NUMBERS.get(code, -32000), "message": code, "data": {
        "code": code, "detail": detail or {}}}}


def invalid(field, rule, id_="c1"):
    return error("InvalidParams", {"field": field, "rule": rule}, id_)


def push(method, **params):
    return {"jsonrpc": "2.0", "method": method, "params": params}


def version(heads):
    heads = sorted(heads)
    fp = sha(u32(len(heads)) + b"".join(heads))
    v = {"count": len(heads), "fingerprint": fp.hex(), "frontier_ref": sha(b"example ref" + fp)[:16].hex()}
    if len(heads) <= 64:
        v["heads"] = [x.hex() for x in heads]
    return v


def wide(n, label):
    """A version too wide to list."""
    heads = sorted(sha(b"%s %d" % (label, i)) for i in range(n))
    return version(heads)


def token(kind, fields):
    raw = bytes([1, kind]) + fields
    return b64(raw + sha(b"deve-notebook.token\0" + raw)[:16])


def compact(v):
    return json.dumps(v, ensure_ascii=False, separators=(",", ":")).encode()


def page(method, params, fp, position):
    kept = {k: v for k, v in params.items() if k not in ("at", "page") and v != {}}
    return token(2, sha(compact({"method": method, "params": kept})) + h(fp) + b"\x01" + position)


def prefix(commits, generation=GENERATION):
    """S2 §5.1's prefix fingerprint after these commits, each a list of OpIds."""
    tag = b"deve-notebook.delivery\0"
    fp = sha(tag + generation)
    for n, ops in enumerate(commits, 1):
        fp = sha(tag + fp + u64(n) + u64(len(ops)) + b"".join(ops))
    return fp


def cursor(commits, v, doc=None, generation=GENERATION):
    scope = b"\0" + bytes(32) if doc is None else b"\1" + doc
    return token(1, sha(INSTANCE) + generation + REPO + bytes(16) + scope + u64(len(commits))
                 + prefix(commits, generation) + h(v["fingerprint"]))


# ------------------------------------------------------------------ commands and their receipts
OWN = {"doc": "id", "node": "id", "parent": "id", "dst": "id", "target_author": "actor", "expected": "branch",
       "to": "branch"}


def number(v):
    return int(re.search(r"\((\d+)\)", v).group(1)) if isinstance(v, str) else v


def params_of(vector, creating_key, request_id):
    """A P5 command vector as flat JSON params, in the wire's order."""
    v = P5["commands"][vector]
    a = v["args"]
    out = {"creating_key": creating_key.hex(), "request_id": rid(request_id), "digest": v["digest"],
           "repo": REPO.hex(), "method_version": 1, "author": p5.actor(v["author"]).hex()}
    for field, _ in p5.SCHEMA[v["method"]]:
        if field == "B":
            b = a["B"]
            out["branch"] = NAMES[b["branch"]].hex()
            out["base"] = sorted(OID[n].hex() for n in b["base"])
            out["intent"] = p5.intent(number(b["intent"])).hex()
        elif field == "input":
            out["input"] = {"splices": [{"pos": p, "len": n, "text": t} for p, n, t in a["input"]["splices"]]}
        elif field in ("intent", "target_intent"):
            out[field] = p5.intent(number(a[field])).hex()
        elif field == "targets":
            out["targets"] = sorted(OID[n].hex() for n in a["targets"])
        elif field in OWN:
            if a[field] is None:
                continue
            name = a[field]
            out[field] = (p5.actor(name) if OWN[field] == "actor" else NAMES.get(name) or OID[name]).hex()
        else:
            out[field] = a[field]
    return v["method"], out


def rid(n):
    return "%032x" % n


def made(method, n, key="K", branch=MAIN_ID, base=(), intent=None, repo=None, digest=None, **own):
    """A command of this script's own, as flat JSON params in the wire's order. IDs are bytes."""
    typed = dict(own)
    intent = p5.intent(intent or 4000 + n)
    if method.startswith("branch."):
        typed["intent"] = intent
    else:
        typed["B"] = p5.Bv(branch, list(base), intent)
    if "input" in typed:
        typed["input"] = ("whole" if isinstance(own["input"], str) else "splices", own["input"])
    raw = p5.command(repo or REPO, method, P, p5.encode_args(method, typed))
    out = {"creating_key": KEY[key].hex(), "request_id": rid(n), "digest": digest or p5.digest(raw).hex(),
           "repo": (repo or REPO).hex(), "method_version": 1, "author": P.hex()}
    for field, _ in p5.SCHEMA[method]:
        v = typed[field]
        if field == "B":
            out.update(branch=branch.hex(), base=sorted(b.hex() for b in base), intent=intent.hex())
        elif field == "input":
            out["input"] = {"whole": v[1]} if v[0] == "whole" else {"splices": [{"pos": a, "len": b, "text": c} for a, b, c in own["input"]]}
        elif field == "targets":
            out["targets"] = sorted(b.hex() for b in v)
        elif v is not None:
            out[field] = v.hex() if isinstance(v, bytes) else v
    return out


def receipt(params, ops=(), tag=0, detail=None, code=None, failing=None, form=1):
    rec = {"creating_key": h(params["creating_key"]), "request_id": h(params["request_id"]), "received": None,
           "digest": h(params["digest"]), "form": form, "detail_tag": tag, "detail": detail,
           "state": s1.STATE_REJECTED if code else s1.STATE_COMMITTED}
    if code:
        rec.update(code=code, failing=failing)
    else:
        rec["ops"] = list(ops)
    built = s1.build(rec)
    state = "committed"
    if code:
        state = {"rejected": {"code": code}}
        if failing:
            state["rejected"]["failing"] = {"index": failing[0]}
            if failing[1]:
                state["rejected"]["failing"]["op"] = failing[1].hex()
    out = {"repo": params["repo"], "creating_key": params["creating_key"], "request_id": params["request_id"],
           "digest": params["digest"], "state": state, "op_count": str(len(ops)), "detail_tag": tag,
           "detail_bytes": str(len(built["detail"])), "fingerprint": built["fingerprint"].hex(),
           "ops": [{"op": o.hex(), "new": new} for o, new in list(ops)[:1024]]}
    if len(built["detail"]) <= 65536:
        out["detail"] = b64(built["detail"])
    return out


def answer(r, base=None):
    out = {"outcome": {"receipt": r}}
    if base is not None:
        out["next_base"] = {"version": version(base)}
    return result(out)


def move(new_kind=None, node=None, parent=bytes(32), name=""):
    child = b"\0" + bytes([{"dir": 1, "doc": 2}[new_kind]]) if new_kind else b"\1" + node
    return bytes([p5.P_MOVE]) + child + parent + p5.string(name)


def own_op(params, target, payload, parents, auth_deps):
    """The OpId of an op that K builds under gH."""
    body = p5.op_body(REPO, target, h(params["branch"]), KEY["K"], P, OID["gH"], h(params["intent"]), parents,
                      auth_deps, payload)
    return sha(p5.TAG_OP_ID + body)


def tree_op(params, payload, parents=None):
    """A tree command's op on store_S, whose tree heads are {m1}. A later op has gH in its past already."""
    return own_op(params, b"\1", payload, parents or [OID["m1"]], [] if parents else [OID["gH"]])


def built(vector):
    return [h(o["op_id"]) for o in P5["commands"][vector]["built_ops"]]


# ------------------------------------------------------------------ the table
EXAMPLES = []
REF, REF2 = "result.version.frontier_ref", "result.next_base.version.frontier_ref"


def ex(id_, cls="host", **k):
    e = {"id": id_, "class": cls}
    if cls == "host":
        e["store"] = k.pop("store", "store_S")
    for name in ("note", "form", "cause", "diff", "connection", "session", "before", "use", "limits", "method", "send", "fill", "raw",
                 "binary", "size", "reply", "repeat", "pushes", "close", "volatile", "pipe", "http"):
        if name in k:
            v = k.pop(name)
            if v is not None:
                e[name] = v
    assert not k, k
    EXAMPLES.append(e)
    return e


def closed(code, reason):
    return {"code": code, "reason": reason}


def sessions():
    hello = {"version": 1, "client": {"name": "deve", "version": "0.1.0"}, "required_capabilities": [],
             "repo": REPO.hex(), "instance": b64(INSTANCE)}
    limits = {"message_bytes": 2097152, "request_bytes": 16777216, "part_bytes": 262144, "parts": 64,
              "assemblies_bytes": "67108864", "assembly_ms": 60000, "snapshot_bytes": str(SNAPSHOT_BYTES),
              "window_min_bytes": 2097152, "read_deadline_ms": READ_DEADLINE_MS}
    answer_ = {"version": 1, "capabilities": [], "repo": REPO.hex(), "instance": b64(INSTANCE),
               "host_key": KEY["K"].hex(), "author": P.hex(), "challenge": b64(CHALLENGE), "limits": limits}
    vol = ["result.instance", "result.challenge", "result.limits.snapshot_bytes", "result.limits.read_deadline_ms"]
    ex("hello", session="new", send=call("hello", hello), reply=result(answer_), volatile=vol)
    low = {"assemblies_bytes": 202, "snapshot_bytes": 1257, "window_min_bytes": 619}
    ex("hello.limits", session="new", limits=low, send=call("hello", hello),
       volatile=["result.instance", "result.challenge", "result.limits.read_deadline_ms"],
       reply=result(dict(answer_, limits=dict(limits, assemblies_bytes="202", snapshot_bytes="1257", window_min_bytes=619))))
    second = (int.from_bytes(CHALLENGE, "big") + 1).to_bytes(32, "big")
    ex("hello.next", before=["hello"], connection="new", session="new", send=call("hello", hello), volatile=vol,
       reply=result(dict(answer_, challenge=b64(second))))
    ex("hello.no-author", store="store_0", session="new", send=call("hello", hello), volatile=vol,
       note="The store is empty, so the host's key has no grant.",
       reply=result({k: v for k, v in answer_.items() if k != "author"}))
    ex("hello.other-version", session="new", note="W2: the rest of a later protocol's hello is not read.",
       send=call("hello", {"version": 2, "agent": "later"}),
       reply=error("IncompatibleClient", {"reason": {"version": {"supported": [1]}}}),
       close=closed(1008, "IncompatibleClient"))
    ex("hello.capability", session="new", note="This host has no capability, so the first one is missing.",
       send=call("hello", dict(hello, required_capabilities=["stream.wide", "sync"])),
       reply=error("IncompatibleClient", {"reason": {"capability": {"index": 0}}}),
       close=closed(1008, "IncompatibleClient"))
    ex("hello.no-version", session="new", note="Two faults: version is the first field.",
       send=call("hello", {"agent": "later"}), reply=invalid("version", "Missing"))
    ex("hello.version-twice", session="new", note="Two faults again.",
       raw='{"jsonrpc":"2.0","id":"c1","method":"hello","params":{"version":1,"agent":"later","version":1}}',
       reply=invalid("version", "Duplicate"))
    ex("hello.after-invalid", session="new", before=["hello.no-version"], volatile=vol,
       note="A refused hello leaves the connection as it was.", send=call("hello", hello, "c2"),
       reply=result(answer_, "c2"))
    ex("hello.descriptor", session="new", volatile=vol, reply=result(answer_),
       note="A client that may create the store sends its descriptor. This store exists, so it is opened as it is.",
       send=call("hello", dict(hello, descriptor={"root_key": KEY["R"].hex(), "nonce": "0" * 32})))
    ex("hello.refused-store", "codec", session="new", note="The store named by the call did not open. The process and its other stores go on.",
       send=call("hello", hello), reply=error("OpenFailed", {"code": "StoreLocked", "detail": {}}),
       close=closed(1011, "OpenFailed"))
    ex("hello.required", session="new", send=call("repo.status", {}), reply=error("HelloRequired"))
    ex("hello.required.write", session="new", note="Nothing is decoded or stored.",
       send=call("doc.create", {}), reply=error("HelloRequired"))
    ex("hello.repeated", send=call("hello", hello), reply=error("InvalidRequest", {"reason": "HelloRepeated"}))
    proof = S2["sessions"]["S1"]
    assert h(proof["challenge"]) == CHALLENGE
    bind = {"key": proof["key"], "signature": b64(h(proof["signature"]))}
    bound = result({"key": proof["key"]})
    ex("session.bind", send=call("session.bind", bind), reply=bound, note="S2's vector S1: D2 binds.")
    ex("session.bind.stale-proof", before=["session.bind"], connection="new", send=call("session.bind", bind),
       reply=error("BadSessionProof"), close=closed(1008, "BadSessionProof"))
    ex("session.bind.host-key", "codec", send=call("session.bind", {"key": KEY["K"].hex(), "signature": b64(bytes(64))}),
       note="The signature is a placeholder. The session keeps the author of hello.",
       reply=result({"key": KEY["K"].hex(), "author": P.hex()}))
    ex("session.bind.bad-proof", send=call("session.bind", dict(bind, signature=b64(bytes(64)))),
       reply=error("BadSessionProof"), close=closed(1008, "BadSessionProof"))
    sent = error("BindNotAllowed", {"reason": "AlreadySent"}, "c2")
    late = error("BindNotAllowed", {"reason": "AfterWrite"}, "c2")
    again = call("session.bind", bind, "c2")
    ex("session.bind.twice", before=["session.bind"], send=again, reply=sent)
    ex("session.bind.root", send=call("session.bind", {"key": KEY["R"].hex(), "signature": b64(bytes(64))}),
       reply=error("BindNotAllowed", {"reason": "RootKey"}))
    ex("session.bind.after-refused", before=["session.bind.root"], send=again, reply=sent,
       note="W20: a refused one counts.")
    ex("session.bind.invalid", send=call("session.bind", {"key": proof["key"]}), reply=invalid("signature", "Missing"))
    ex("session.bind.after-invalid", before=["session.bind.invalid"], send=again, reply=sent)
    ex("session.bind.after-write", before=["bounds.name"], send=again, reply=late,
       note="A write call closes the binding, also when its params were refused.")
    ex("session.bind.after-finish", before=["write.finish.none"], send=again, reply=late,
       note="write.finish is a write call, also without an assembly.")
    ex("session.bind.after-part", before=["write.part.none"], send=again, reply=dict(bound, id="c2"),
       note="write.part is none.")
    ex("session.bind.after-notification", before=["envelope.notification"], send=again, reply=dict(bound, id="c2"),
       note="A message without an ID counts as nothing.")
    status = {"repo": REPO.hex(), "instance": b64(INSTANCE), "state": "initialized", "readable_versions": [1]}
    ex("repo.status", send=call("repo.status", {}), reply=result(status), volatile=["result.instance"])
    ex("repo.status.empty", store="store_0", send=call("repo.status", {}), volatile=["result.instance"],
       reply=result(dict(status, state="uninitialized")))


def envelope():
    st = '"method":"repo.status","params":{}'
    req = lambda reason, id_=None: error("InvalidRequest", {"reason": reason}, id_)
    ex("envelope.syntax", raw='{"jsonrpc":"2.0","id":"c1",' + st, reply=error("ParseError", id_=None))
    ex("envelope.batch", raw='[{"jsonrpc":"2.0","id":"c1",' + st + "}]", reply=req("Batch"))
    ex("envelope.empty-batch", raw="[]", reply=req("Batch"))
    ex("envelope.not-object", raw='"hello"', reply=req("NotObject"))
    ex("envelope.binary", raw='{"jsonrpc":"2.0","id":"c1",' + st + "}", binary=True, reply=req("Binary"),
       note="The same text in a binary message.")
    ex("envelope.duplicate", raw='{"jsonrpc":"2.0","id":"c1","\\u0069d":"c2",' + st + "}", reply=req("Duplicate"))
    ex("envelope.unknown", raw='{"jsonrpc":"2.0","id":"c1",' + st + ',"trace":1}', reply=req("Unknown", "c1"))
    ex("envelope.version", raw='{"jsonrpc":"1.0","id":"c1",' + st + "}", reply=req("Version", "c1"))
    ex("envelope.method", raw='{"jsonrpc":"2.0","id":"c1","params":{}}', reply=req("Method", "c1"))
    ex("envelope.unknown-method", send=call("doc.append", {}), reply=error("MethodNotFound"))
    ex("envelope.params-missing", raw='{"jsonrpc":"2.0","id":"c1","method":"repo.status"}',
       reply=invalid("params", "Missing"))
    ex("envelope.params-list", raw='{"jsonrpc":"2.0","id":"c1","method":"repo.status","params":[]}',
       reply=invalid("params", "Type"))
    deep = lambda n: '{"jsonrpc":"2.0","id":"c1","method":"repo.status","params":' + "[" * n + "]" * n + "}"
    ex("envelope.depth", raw=deep(126), reply=invalid("params", "Type"), note="127 levels, with the message's own.")
    ex("envelope.too-deep", raw=deep(127), reply=error("ParseError", id_=None), note="128 levels.")
    ex("envelope.call-id.again", before=["repo.status"], send=call("repo.status", {}), volatile=["result.instance"],
       note="The ID of a call that has been answered is free again.", reply=result({
           "repo": REPO.hex(), "instance": b64(INSTANCE), "state": "initialized", "readable_versions": [1]}))
    m, p = params_of("T1", KEY["K"], 90)
    ex("envelope.notification", raw=json.dumps({"jsonrpc": "2.0", "method": m, "params": p}),
       note="A command without an ID: no answer, nothing stored, and session.bind stays open.")
    for name, id_ in (("", '"a b"'), (".empty", '""'), (".number", "7"), (".null", "null"), (".long", '"%s"' % ("c" * 129))):
        ex("envelope.call-id" + name, raw='{"jsonrpc":"2.0","id":' + id_ + "," + st + "}",
           close=closed(1008, "InvalidCallId"))
    ex("envelope.call-id.widest", send=call("repo.status", {}, "a.B-9_:" + "c" * 121), volatile=["result.instance"],
       reply=result({"repo": REPO.hex(), "instance": b64(INSTANCE), "state": "initialized", "readable_versions": [1]},
                    "a.B-9_:" + "c" * 121))
    ex("envelope.call-id.in-flight", "codec", cause="in-flight", close=closed(1008, "DuplicateCallId"),
       note="A second call with the ID of one whose answer has not been sent.")
    ex("envelope.size", size=2097153, reply=error("MessageTooLarge", {"limit": 2097152}, None),
       close=closed(1009, "MessageTooLarge"), note="A text message of 2,097,153 bytes.")
    ex("http.subprotocol", http={"status": 400}, note="The upgrade offers no deve.v1.")
    ex("http.full", http={"status": 503}, limits={"connections": 1},
       note="A second connection while the first is open.")


def strict():
    """S2 §4.2's refusals and equalities, in raw text."""
    def edit(id_, old, new, field, rule, note=None):
        text = json.dumps(call(*params_of("C7", KEY["D2"], 60)), ensure_ascii=False)
        assert text.count(old) >= 1, (id_, old)
        ex("strict." + id_, store="store_C7", note=note, raw=text.replace(old, new, 1), reply=invalid(field, rule))

    base = OID["t0"].hex()
    c0 = OID["c0"].hex()
    edit("duplicate", '"merge": false', '"merge": false, "merge": false', "merge", "Duplicate")
    edit("duplicate-escaped", '"doc": "', '"\\u0064oc": "%s", "doc": "' % c0,
         "doc", "Duplicate")
    edit("duplicate-nested", '"pos": 1', '"pos": 1, "pos": 1', "input.splices[0].pos",
         "Duplicate")
    edit("unknown", '"merge": false', '"merge": false, "force": true', "params", "Unknown")
    edit("unknown-nested", '"pos": 1', '"pos": 1, "unit": "byte"', "input.splices[0]", "Unknown")
    edit("variant", '"splices"', '"patch"', "input", "Variant")
    edit("type", '"base": ["%s"]' % base, '"base": "%s"' % base, "base", "Type")
    edit("null", '"merge": false', '"merge": null', "merge", "Null")
    edit("missing", '"merge": false, ', "", "merge", "Missing")
    edit("hex-case", base, base.upper(), "base[0]", "Hex")
    edit("hex-short", base, base[:-1], "base[0]", "Hex")
    edit("surrogate", "\U0001f642", "\\uD800", "input.splices[0].text", "Surrogate")
    edit("negative", '"pos": 1', '"pos": -1', "input.splices[0].pos", "Integer")
    edit("negative-zero", '"pos": 1', '"pos": -0', "input.splices[0].pos", "Integer")
    edit("fraction", '"pos": 1', '"pos": 1.0', "input.splices[0].pos", "Integer")
    edit("exponent", '"pos": 1', '"pos": 1e0', "input.splices[0].pos", "Integer")
    edit("range", '"pos": 1', '"pos": 4294967296', "input.splices[0].pos", "Integer")
    edit("boolean", '"merge": false', '"merge": 0', "merge", "Type")
    two = sorted([c0, base])
    edit("set-order", '"base": ["%s"]' % base, '"base": ["%s", "%s"]' % (two[1], two[0]), "base[1]",
         "Order")
    edit("set-duplicate", '"base": ["%s"]' % base, '"base": ["%s", "%s"]' % (base, base),
         "base[1]", "Order")
    edit("range-long", '"pos": 1', '"pos": 1' + "0" * 30, "input.splices[0].pos", "Integer")
    edit("exponent-huge", '"pos": 1', '"pos": 1e999', "input.splices[0].pos", "Integer",
         "Legal JSON. A parser that makes it a float has no value for it.")
    edit("first-field", '"method_version": 1', '"method_version": 2', "method_version", "Value",
         "Two faults: the first in the table's order is reported.")
    EXAMPLES[-1]["raw"] = EXAMPLES[-1]["raw"].replace('"merge": false', '"merge": null')
    edit("field-before-unknown", '"merge": false', '"force": true, "merge": null', "merge", "Null",
         "Two faults: an unknown member comes last.")
    edit("missing-before-duplicate", '"merge": false', '"input": {"splices": []}', "merge", "Missing",
         "Two faults: input occurs twice, and is the later field.")
    edit("element-before-order", '"base": ["%s"]' % base, '"base": ["%s", "%s", "0"]' % (two[1], two[0]), "base[2]", "Hex",
         "Two faults: the order of a set is judged last.")
    edit("surrogate-names", '"merge": false', '"merge": false, "\\ud800": 1, "\\ud801": 2', "params", "Unknown",
         "Two names, not one twice.")
    whole = '"input": {"splices": [{"pos": 1, "len": 1, "text": "\U0001f642"}]}'
    edit("choice-empty", whole, '"input": {}', "input", "Type", "No member.")
    edit("choice-two", whole, '"input": {"splices": [], "whole": "a"}', "input", "Type", "Two members.")
    edit("choice-repeated", whole, '"input": {"splices": [], "splices": []}', "input", "Type", "Two members again.")
    edit("choice-bare", whole, '"input": "splices"', "input", "Variant", "This variant has content.")
    text = json.dumps(call(*params_of("C7", KEY["D2"], 60)), ensure_ascii=False)
    splices = '[{"pos": 1, "len": 0, "text": "x"}, {"pos": 0, "len": 0, "text": "y"}]'
    ex("strict.splices", store="store_C7",
       raw=re.sub(r"\[\{.*\}\]", lambda _: splices, text), reply=error("SplicesOutOfOrder", {"index": 1}))
    ex("strict.whole", store="store_C7", note="Until P5-7 fixes the diff's constants.",
       raw=re.sub(r'"input": \{.*\}\}\}', lambda _: '"input": {"whole": "a"}}}', text),
       reply=invalid("input.whole", "Unsupported"))

    begin = {"creating_key": KEY["K"].hex(), "request_id": rid(61), "digest": "0" * 64, "total_bytes": "1",
             "part_count": 1}
    for id_, total, rule in (("u64-number", 9007199254740993, "Type"), ("u64-zero", "01", "Integer"),
                             ("u64-range", "18446744073709551616", "Integer")):
        ex("strict." + id_, send=call("write.begin", dict(begin, total_bytes=total)), reply=invalid("total_bytes", rule))
    submit = {"creating_key": KEY["K"].hex(), "request_id": rid(62), "digest": "0" * 64, "repo": REPO.hex()}
    for id_, text in (("base64-alphabet", "Zm-_"), ("base64-padding", "Zg"), ("base64-pad-bits", "Zh=="),
                      ("base64-whitespace", "Zm9v\n")):
        ex("strict." + id_, send=call("entry.submit", dict(submit, frames=[text])), reply=invalid("frames[0]", "Base64"))
    ex("strict.no-frames", send=call("entry.submit", dict(submit, frames=[])), reply=invalid("frames", "Length"))
    ex("strict.signature",
       send=call("session.bind", {"key": KEY["D2"].hex(), "signature": b64(bytes(63))}),
       reply=invalid("signature", "Base64"))

    # P5-0's own bounds, from its vectors' shapes.
    _, rename = params_of("T3", KEY["K"], 63)
    ex("bounds.reserved-node", note="P5-0: the node is reported, not the name.",
       send=call("tree.rename", dict(rename, node=ROOT, name="a/b")), reply=invalid("node", "ReservedNode"))
    ex("bounds.name", send=call("tree.rename", dict(rename, name="..")), reply=invalid("name", "InvalidName"))
    for id_, name in (("dot", "."), ("slash", "a/b"), ("nul", "a\0b"), ("empty", ""), ("long", "\u00e9" * 128)):
        ex("bounds.name." + id_, send=call("tree.rename", dict(rename, name=name)), reply=invalid("name", "InvalidName"),
           note="256 bytes, 128 scalars." if id_ == "long" else None)
    _, anchor = params_of("AC1", KEY["K"], 64)
    ex("bounds.message", send=call("anchor.create", dict(anchor, message="m" * 16385)),
       reply=invalid("message", "MessageTooLong"))
    _, alias = params_of("AL1", KEY["K"], 65)
    ex("bounds.alias", send=call("branch.alias.put", dict(alias, name="main")), reply=error("AliasReserved"))
    ex("bounds.alias.first", send=call("branch.alias.put", dict(alias, name="main", to="0")), reply=error("AliasReserved"),
       note="Two faults: the name's own bound comes before the next field.")

    # Equal spellings, one digest.
    params = params_of("C7", KEY["D2"], 1)[1]
    good = edit_answer(params)
    vol = [REF2]
    text = json.dumps(call("doc.edit", params))
    assert "\\ud83d\\ude42" in text
    ex("equal.surrogate-pair", store="store_C7", raw=text, reply=good, volatile=vol)
    back = dict(reversed(list(params.items())))
    text = json.dumps({"params": back, "method": "doc.edit", "id": "c1", "jsonrpc": "2.0"}, ensure_ascii=False, indent=1)
    ex("equal.order", store="store_C7", raw=text, reply=good, volatile=vol)
    text = json.dumps(call("doc.edit", params), ensure_ascii=False).replace('"doc.edit"', '"doc\\u002eedit"')
    ex("equal.escapes", store="store_C7", raw=text.replace('"merge"', '"m\\u0065rge"'),
       reply=good, volatile=vol)
    d4 = P5["negative"]["D4"]
    _, t1 = params_of("T1", KEY["K"], 66)
    name = h(d4["request"])
    name = name[-(len(name) - len(h(P5["commands"]["T1"]["request"])) + 6):].decode()
    made = dict(t1, name=name, digest=d4["digest"])
    op = tree_op(made, move("doc", name=name))
    ex("equal.no-normalization", send=call("doc.create", made), volatile=[REF2],
       note="T1's name with e and U+0301: kept as given, so another digest than T1's.",
       reply=answer(receipt(made, [(op, True)], s1.TAG_CREATED, {"node": op}), [op]))


def edit_answer(params):
    ops = built("C7")
    return answer(receipt(params, [(o, True) for o in ops]), ops)


def at(id_, reply):
    return dict(reply, id=id_)


def set32(ids):
    return u32(len(ids)) + b"".join(sorted(ids))


DOC_C0 = b"\2" + OID["c0"]
TREE_DAG = b"\1" + bytes(32)
NEW = {}  # the ops that several examples share, by a name of this script's own


def commands():
    k = KEY["K"]

    def committed(id_, vector, n, op, base, tag=0, detail=None, note=None):
        m, p = params_of(vector, k, n)
        op = op(p) if callable(op) else op
        ops = [(o, True) for o in (op if isinstance(op, list) else [op])]
        ex(id_, send=call(m, p), volatile=[REF2], note=note,
           reply=answer(receipt(p, ops, tag, detail(op) if detail else None),
                        base if base is not None else [o for o, _ in ops]))
        return ops[0][0]

    def refused(id_, vector, n, code, tag=0, detail=None, note=None):
        m, p = params_of(vector, k, n)
        ex(id_, send=call(m, p), note=note, reply=answer(receipt(p, tag=tag, detail=detail, code=code)))

    def later(id_, before, n, method, op, tag=0, detail=None, note=None, next_=None, **own):
        """A command after others, on the tip they left."""
        p = made(method, n, **own)
        op = op(p)
        id2 = "c%d" % (len(before) + 1)
        ex(id_, before=before, send=call(method, p, id2), volatile=[REF2], note=note,
           reply=at(id2, answer(receipt(p, [(op, True)], tag, detail(op) if detail else None), next_ or [op])))
        return op

    node = lambda op: {"node": op}
    c0, m1, root, trash = OID["c0"], OID["m1"], bytes(32), b"\xff" * 32
    committed("doc.create", "T1", 1, lambda p: tree_op(p, move("doc", name=p["name"])), None, s1.TAG_CREATED, node)
    d = committed("dir.create", "T2", 2, lambda p: tree_op(p, move("dir", name=p["name"])), None, s1.TAG_CREATED, node)
    committed("tree.rename", "T3", 3, lambda p: tree_op(p, move(node=c0, name=p["name"])), None)
    place = lambda n, name: {"node": OID[n], "B": (root, name), "C": (root, name)}
    refused("tree.move", "T4", 4, "NotADirectoryTarget:dst", s1.TAG_TREE, {"nodes": [place("c0", "notes.md")]})
    later("tree.move.done", ["dir.create"], 15, "tree.move",
          lambda p: tree_op(p, move(node=m1, parent=d, name="a.md"), [d]), base=[d], node=m1, dst=d)
    gone = committed("tree.delete", "T5", 5, lambda p: tree_op(p, move(node=m1, parent=trash, name="a.md")), None)
    refused("tree.restore", "T7", 6, "NotTrashedInBase", s1.TAG_TREE, {"nodes": [place("m1", "a.md")]})
    later("tree.restore.done", ["tree.delete"], 16, "tree.restore",
          lambda p: tree_op(p, move(node=m1, name="a.md"), [gone]), base=[gone], node=m1, dst=root)
    NEW["trashed"] = gone
    p = made("tree.rename", 7, base=[m1], intent=2003, node=c0, name="notes.md")
    ex("tree.rename.achieved", send=call("tree.rename", p), volatile=[REF2], note="Already achieved, with no op.",
       reply=answer(receipt(p, [], s1.TAG_ALREADY), [m1]))
    p = made("doc.create", 17, base=[m1], parent=root, name="a.md")
    ex("doc.create.exists", send=call("doc.create", p),
       reply=answer(receipt(p, tag=s1.TAG_TREE, detail={"nodes": [place("m1", "a.md")]}, code="NameExists")))
    p = made("doc.create", 18, base=[sha(b"a head the store lost")], parent=root, name="new.md")
    ex("doc.create.unknown-base", send=call("doc.create", p), reply=answer(receipt(p, code="UnknownBase")),
       note="For a write, the same fault as a read's UnknownBase is a recorded refusal.")
    # A rename, a new node under the old name, and the undo of the rename: two nodes of one name (S2 §2.5).
    one = made("tree.rename", 24, base=[m1], node=m1, name="b.md")
    r = tree_op(one, move(node=m1, name="b.md"))
    ex("twin.rename", send=call("tree.rename", one), volatile=[REF2], reply=answer(receipt(one, [(r, True)]), [r]))
    twin = later("twin.create", ["twin.rename"], 25, "doc.create", lambda p: tree_op(p, move("doc", name="a.md"), [r]),
                 s1.TAG_CREATED, node, base=[r], parent=root, name="a.md")
    back = later("twin.undo", ["twin.rename", "twin.create"], 26, "undo.intent", lambda p: own_op(
        p, b"\1", bytes([p5.P_UNDO]) + P + h(one["intent"]), [twin], []), s1.TAG_VISIBLE_CHANGED,
        lambda _: {"dags": [(TREE_DAG, True)]}, base=[twin], target_author=P, target_intent=h(one["intent"]))
    NEW.update(twin=twin, twin_version=back)

    params = params_of("C7", KEY["D2"], 1)[1]
    ex("doc.edit", store="store_C7", send=call("doc.edit", params), reply=edit_answer(params), volatile=[REF2])
    ex("doc.edit.resend", store="store_C7", before=["doc.edit"], send=call("doc.edit", params, "c2"), volatile=[REF2],
       note="The same receipt, flags included, and the next base again.", reply=at("c2", edit_answer(params)))
    ex("doc.edit.resend.next-connection", store="store_C7", before=["doc.edit"], connection="new", volatile=[REF2],
       send=call("doc.edit", params), reply=edit_answer(params), note="The same key, so the same request.")
    other = made("doc.edit", 1, "D2", base=[OID["t0"]], intent=1000, doc=c0, merge=True, input=[(1, 1, "\U0001f642")])
    ex("doc.edit.conflict", store="store_C7", before=["doc.edit"], send=call("doc.edit", other, "c2"),
       reply=error("RequestConflict", id_="c2"), note="The same request ID with other content.")
    _, p = params_of("C6", KEY["D4"], 23)
    ex("doc.edit.delete", store="store_C6", send=call("doc.edit", p), volatile=[REF2],
       reply=answer(receipt(p, [(built("C6")[0], True)]), built("C6")))
    ex("next-base.unavailable", store="store_C7", limits={"held_heads": 1}, send=call("doc.edit", params),
       note="O5: the two heads do not fit the host's budget. The receipt still comes.",
       reply=result({"outcome": edit_answer(params)["result"]["outcome"], "next_base": {"unavailable": {"count": "2"}}}))

    ac1 = P5["commands"]["AC1"]["built_ops"][0]["op_id"]
    committed("anchor.create", "AC1", 8, h(ac1), [], note="An empty version. The next base is the command's own base.")
    ac2 = h(P5["commands"]["AC2"]["built_ops"][0]["op_id"])
    committed("anchor.create.at-t0", "AC2", 9, ac2, [OID["t0"]])
    payload = bytes([p5.P_ANCHOR]) + p5.string("at-t0") + p5.string("again") + set32([OID["t0"]])
    NEW["anchors"] = (ac2, later(
        "anchor.create.same-name", ["anchor.create.at-t0"], 19, "anchor.create", lambda p: own_op(
            p, b"\0", payload, [], sorted([OID["t0"], OID["gH"]])), next_=[OID["t0"]], base=[OID["t0"]], name="at-t0",
        message="again"))
    changed = lambda _: {"dags": [(DOC_C0, True)]}
    undo = committed("undo.intent", "UN1", 10, built("UN1"), None, s1.TAG_VISIBLE_CHANGED, changed)
    redo = later("redo.ops.done", ["undo.intent"], 20, "redo.ops", lambda p: own_op(
        p, DOC_C0, bytes([p5.P_REVERT]) + set32([undo]), [undo], []), s1.TAG_VISIBLE_CHANGED, changed,
        base=[undo], targets=[undo])
    NEW.update(undo=undo, redo=redo)
    refused("redo.ops", "RD1", 11, "InvalidRevert")
    _, p = params_of("AL1", k, 12)
    ex("branch.alias.put", send=call("branch.alias.put", p), reply=answer(receipt(p)), note="No op and no next base.")
    refused("branch.alias.put.changed", "AL2", 13, "AliasChanged")
    refused("branch.alias.remove", "AL3", 14, "AliasChanged")
    for id_, vector, n in (("branch.alias.put.moved", "AL2", 13), ("branch.alias.remove.done", "AL3", 14)):
        m, p = params_of(vector, k, n)
        ex(id_, before=["branch.alias.put"], send=call(m, p, "c2"), reply=at("c2", answer(receipt(p))))

    # S2 §1.5's rows before the trial.
    m, p = params_of("T1", k, 21)
    ex("row.creating-key", send=call(m, dict(p, creating_key=KEY["D2"].hex())),
       reply=error("CreatingKeyMismatch", {"session_key": k.hex()}))
    ex("row.digest", send=call(m, dict(p, digest="0" * 64)), reply=error("DigestMismatch", {"computed": p["digest"]}))
    foreign = made(m, 21, base=[m1], intent=2001, repo=h(B5["repos"]["R2"]), parent=root, name=p["name"])
    ex("row.repository", send=call(m, foreign), reply=error("RepositoryMismatch", {"repo": REPO.hex()}))
    ex("row.not-initialized", store="store_0", send=call(m, p), reply=error("NotInitialized"))
    _, q = params_of("NB1", KEY["D1"], 22)
    ex("row.author", store="store_S0", send=call(m, q), reply=error("AuthorNotBound"))
    ex("row.host-session", before=["session.bind"], send=call(m, dict(p, creating_key=KEY["D2"].hex()), "c2"),
       reply=error("CommandNeedsHostSession", id_="c2"))
    for code in ("ClockUnavailable", "SignRefused", "DeviceKeyUnavailable"):
        ex("row." + code, "codec", send=call(m, p), reply=error(code))
    whole = made("doc.edit", 1, "D2", base=[OID["t0"]], intent=1000, doc=c0, merge=False, input="a🙂")
    ex("row.BuilderDefect", "codec", diff=True, send=call("doc.edit", whole), reply=error("BuilderDefect"),
       note="W14: the test host enables the diff and fails its check.")
    for code in ("StoreCorrupt", "StoreIo", "CounterOverflow"):
        ex("fatal." + code, "codec", send=call(m, p), reply=error(code, {"outcome": "unknown"}), close=closed(1011, code))
    done = {"upload_id": 1, "creating_key": p["creating_key"], "request_id": p["request_id"], "digest": p["digest"]}
    ex("fatal.finish", "codec", send=call("write.finish", done), reply=error("StoreIo", {"outcome": "unknown"}),
       close=closed(1011, "StoreIo"), note="write.finish settles, so it is a settling call.")
    ex("fatal.read", "codec", send=call("repo.status", {}), reply=error("StoreCorrupt"), close=closed(1011, "StoreCorrupt"))
    ex("fatal.queued", "codec", send=call(m, p), reply=error("StoreStopped", {"cause": "StoreCorrupt"}),
       close=closed(1011, "StoreCorrupt"), note="Another call's job failed. This one was not tried.")
    ex("fatal.idle", "codec", cause="StoreIo", close=closed(1011, "StoreIo"), note="A connection with no call, such as a subscriber's.")
    ex("clean-stop", "codec", cause="stop", close=closed(1001, ""), note="After a signal, or the idle exit.")


def submit(frames, n, key="K"):
    d = p5.digest(p5.signed_entry(REPO, frames)).hex()
    return {"creating_key": KEY[key].hex(), "request_id": rid(n), "digest": d, "repo": REPO.hex(),
            "frames": [b64(f) for f in frames]}


def entries():
    p = submit([frame("g1")], 30)
    first = answer(receipt(p, [(OID["g1"], True)], form=2))
    ex("entry.submit", store="store_0", send=call("entry.submit", p), note="The first grant, on an empty store.", reply=first)
    ex("entry.submit.resend", store="store_0", before=["entry.submit"], send=call("entry.submit", p, "c2"),
       note="The record is found before the store's state is judged.", reply=at("c2", first))
    ex("entry.submit.genesis-twice", send=call("entry.submit", p), reply=error("InitLedgerNotEmpty"))
    w = submit([frame("m1")], 31)
    ex("row.not-initialized.entry", store="store_0", send=call("entry.submit", w), reply=error("NotInitialized"))
    judgment = sha(b"example judgment")[:16].hex()
    G = {"store": "store_G"}
    W = ["entry.submit.waiting"]
    ex(W[0], send=call("entry.submit", w), volatile=["result.outcome.waiting.judgment"], note="m1's parent c0 is missing.",
       reply=result({"outcome": {"waiting": {"count": 1, "judgment": judgment}}}), **G)
    q = {"request_id": w["request_id"], "digest": w["digest"]}
    use = {"params.judgment": "entry.submit.waiting#reply.result.outcome.waiting.judgment"}
    m = dict(q, judgment=judgment, page=0)
    missing = result({"missing": [OID["c0"].hex()]})
    ex("request.missing", before=W, use=use, send=call("request.missing", m, "c2"), reply=at("c2", missing), **G)
    ex("request.missing.next-connection", before=W, connection="new", use=use, send=call("request.missing", m),
       reply=missing, note="The list belongs to the key, not to the connection.", **G)
    ex("request.missing.past-the-end", before=W, use=use, send=call("request.missing", dict(m, page=1), "c2"),
       reply=invalid("page", "NoSuchPage", "c2"), **G)
    ex("request.missing.other-request", before=W, use=use, send=call("request.missing", dict(m, request_id=rid(99)), "c2"),
       reply=invalid("judgment", "Mismatch", "c2"), **G)
    ex("request.missing.expired", send=call("request.missing", m), reply=error("PageCursorInvalid:WaitingExpired"))
    ex("request.status.waiting", before=W, send=call("request.status", q, "c2"), reply=result({"outcome": "waiting"}, "c2"), **G)
    bind = [e for e in EXAMPLES if e["id"] == "session.bind"][0]
    O = W + ["other-key.bind"]
    # D2's test proof for the next challenge, with the seed of S2's S1 vector.
    proof = "UjQrEzzW3iKGnpo3x3RPVra5+xB76Wmrpk266X21/XtAF2+y2E0CVhe0ycvQqd+cwG/BSbuGJwYyeGQMrKVHBg=="
    ex(O[1], before=W, connection="new", send=call("session.bind", {"key": KEY["D2"].hex(), "signature": proof}),
       reply=bind["reply"], note="D2 proves the second connection's challenge.", **G)
    ex("request.missing.other-key", before=O, use=use, send=call("request.missing", m, "c2"),
       reply=error("PageCursorInvalid:WaitingExpired", id_="c2"), note="W25.", **G)
    ex("request.status.other-key", before=O, send=call("request.status", q, "c2"), reply=result({"outcome": "unknown"}, "c2"),
       note="A request ID belongs to its creating key.", **G)
    other = submit([frame("c0")], 31)
    ex("entry.submit.waiting.conflict", before=W, send=call("entry.submit", other, "c2"), reply=error("RequestConflict", id_="c2"),
       note="A claim's digest binds its ID, too.", **G)
    dep = submit([frame("c0")], 35)
    ex("entry.submit.dependency", before=W, send=call("entry.submit", dep, "c2"),
       reply=at("c2", answer(receipt(dep, [(OID["c0"], True)], form=2))), **G)
    ex("entry.submit.waiting.resend", before=W + ["entry.submit.dependency"], send=call("entry.submit", w, "c3"),
       note="The same bytes are judged again.", reply=at("c3", answer(receipt(w, [(OID["m1"], True)], form=2))), **G)

    bad = frame("t0")[:-64] + bytes(64)
    b = submit([bad], 32)
    r = receipt(b, code="BadSignature", failing=(0, OID["t0"]), form=2)
    ex("entry.submit.rejected", send=call("entry.submit", b), reply=answer(r))
    ex("request.status.entry", before=["entry.submit.rejected"], reply=result({"outcome": {"receipt": r}}, "c2"),
       send=call("request.status", {"request_id": b["request_id"], "digest": b["digest"]}, "c2"))
    short = submit([b"\0\0"], 33)
    ex("entry.submit.unframed", send=call("entry.submit", short), note="A frame that fails stage 1 has no OpId.",
       reply=answer(receipt(short, code="Malformed{framing}", failing=(0, None), form=2)))
    b = submit([frame("c0")[:-64] + bytes(64)], 36)
    ex("entry.submit.bad-dependency", send=call("entry.submit", b),
       reply=answer(receipt(b, code="BadSignature", failing=(0, OID["c0"]), form=2)), **G)
    b = submit([frame("m1")], 37)
    ex("entry.submit.depends-on-rejected", before=["entry.submit.bad-dependency"], send=call("entry.submit", b, "c2"),
       note="c0 was seen only in a rejected entry of this key, so m1 does not wait for it.",
       reply=at("c2", answer(receipt(b, code="DependsOnRejectedRequest", failing=(0, OID["m1"]), form=2))), **G)

    for name, order, prior in (("ordered", ["c0", "m1"], []), ("parked", ["m1", "c0"], []),
                               ("supplied", ["m1", "c0"], ["entry.submit.bad-dependency"])):
        trial = submit([frame(n) for n in order], 38)
        ex("entry.submit." + name, before=prior or None, send=call("entry.submit", trial),
           reply=answer(receipt(trial, [(OID[n], True) for n in order], form=2)), **G)

    C = {"store": "store_C7"}
    p = params_of("C7", KEY["D2"], 1)[1]
    q = {"request_id": p["request_id"], "digest": p["digest"]}
    r = receipt(p, [(o, True) for o in built("C7")])
    ex("request.status", before=["doc.edit"], send=call("request.status", q, "c2"),
       reply=result({"outcome": {"receipt": r}}, "c2"), **C)
    ex("request.status.next-connection", before=["doc.edit"], connection="new", send=call("request.status", q),
       reply=result({"outcome": {"receipt": r}}), note="Recovery after a lost answer.", **C)
    ex("request.status.unknown", send=call("request.status", q), reply=result({"outcome": "unknown"}), **C)
    ex("request.status.conflict", before=["doc.edit"], send=call("request.status", dict(q, digest="0" * 64), "c2"),
       reply=result({"outcome": "RequestConflict"}, "c2"), **C)
    d = dict(q, fingerprint=r["fingerprint"], section=1, page="0")
    ex("request.detail.inline", before=["doc.edit"], send=call("request.detail", d, "c2"),
       note="The receipt carries this page already.", reply=invalid("page", "NoSuchPage", "c2"), **C)
    ex("request.detail.conflict", before=["doc.edit"], send=call("request.detail", dict(d, digest="0" * 64), "c2"),
       reply=error("RequestConflict", id_="c2"), **C)
    ex("request.detail.changed", before=["doc.edit"], send=call("request.detail", dict(d, fingerprint="0" * 64), "c2"),
       reply=error("PageCursorInvalid:ReceiptChanged", id_="c2"), **C)
    ex("request.detail.no-record", send=call("request.detail", d), note="W4.",
       reply=error("PageCursorInvalid:ReceiptChanged"), **C)
    ex("request.detail.section", send=call("request.detail", dict(d, section=3)), reply=invalid("section", "Value"), **C)

    grant = OID["g4"]
    payload = bytes([p5.P_REVOCATION]) + grant + b"\1"
    many = sorted(sha(p5.TAG_OP_ID + p5.op_body(REPO, b"\0", MAIN_ID, KEY["R"], ROOT_ACTOR, None,
                                               p5.intent(i), [grant], [], payload)) for i in range(1, 2101))
    why = {"reason": 1, "candidates": [{"grant": grant, "expires_at": None, "revocations": many}]}
    r = receipt(p, tag=s1.TAG_SIGNING, detail=why, code="SigningRefused:Revoked")
    ex("receipt.wide-detail", "codec", method="request.status", reply=result({"outcome": {"receipt": r}}),
       note="A detail over 65,536 bytes is not inline: 2,100 revocations of D2's g4.")
    raw = s1.DETAIL_ENCODERS[s1.TAG_SIGNING](why)
    head = raw[:-32 * len(many)]
    assert raw == head + b"".join(many)
    for n, (a, b) in enumerate(((0, 65536), (65536, len(raw)))):
        ex("request.detail.detail-%d" % n, "codec", note="A page of that detail.",
           send=call("request.detail", dict(d, fingerprint=r["fingerprint"], section=2, page=str(n))),
           reply=result({"content": {"detail": ""}}),
           fill={"reply.result.content.detail": {"head": b64(head), "revocations": len(many), "from": a, "to": b}})


def receipts():
    """One receipt for every recorded code, and S1's own records."""
    short = lambda r: r["detail_len"] < 1200 and not isinstance(r["inputs"].get("ops"), dict)
    known = set()
    for r in S1["core"] + S1["extra"]:
        i = r["inputs"]
        if i["state"] == 3 or not short(r):
            continue
        out = {"repo": REPO.hex(), "creating_key": i["creating_key"], "request_id": i["request_id"], "digest": i["digest"]}
        detail = h(r.get("detail_hex") or "")
        out["state"] = "committed"
        if i["state"] == 2:
            j = {"code": i["code"]}
            if i["failing"]:
                j["failing"] = dict(zip(("index", "op"), [x for x in i["failing"] if x is not None]))
            out["state"] = {"rejected": j}
            known.add(i["code"])
        ops = i.get("ops") or []
        out.update(op_count=str(len(ops)), detail_tag=i["detail_tag"], detail_bytes=str(len(detail)),
                   fingerprint=r["fingerprint"], ops=[{"op": o, "new": new} for o, new in ops], detail=b64(detail))
        ex("receipt.s1." + r["name"], "codec", method="request.status", reply=result({"outcome": {"receipt": out}}),
           note="S1's record vector of this name.", form="entry" if i["form"] == 2 else None)

    with open(os.path.join(RESEARCH, "..", "..", "crates", "deve-model", "src", "code.rs"), encoding="utf-8") as f:
        rust = f.read()
    root, trash = bytes(32), b"\xff" * 32
    c0, m1, d, e = OID["c0"], OID["m1"], sha(b"example directory"), sha(b"example directory inside it")
    notes, a = (root, "notes.md"), (root, "a.md")
    trees = {  # S1 §3: the nodes each code names, with their places in B and in C
        "NodeNotInBase": [(m1, None, a)],
        "TargetTrashed": [(c0, (trash, "notes.md"), (trash, "notes.md"))],
        "TargetUnplaced": [(c0, notes, None)],
        "NodeChanged:name": [(m1, a, (root, "b.md"))],
        "NodeChanged:parent": [(m1, a, (d, "a.md"))],
        "NodeNotPlaced:parent": [(d, (root, "d"), (trash, "d"))],
        "NodeNotPlaced:dst": [(d, (root, "d"), (trash, "d")), (e, (d, "e"), (d, "e"))],
        "NotADirectoryTarget:parent": [(c0, notes, notes)],
        "NotADirectoryTarget:dst": [(c0, notes, notes)],
        "NotTrashedInBase": [(m1, a, a)],
        "DescendantsChanged": [(d, (root, "d"), (root, "d")), (m1, a, (d, "a.md"))],
        "NameExists": [(c0, notes, notes), (m1, a, a)],
        "WouldCreateCycle": [(d, (root, "d"), (root, "d")), (e, (d, "e"), (d, "e"))],
    }
    leased = p5.grant_payload(KEY["K"], [("P", "person", "P")], True, "any", 31, 1800000000, None, "leased")
    lease_id = sha(p5.TAG_OP_ID + p5.op_body(REPO, b"\0", MAIN_ID, KEY["R"], ROOT_ACTOR, None,
                                            p5.intent(3001), [OID["g1"]], [], leased))
    by_command = {"UnknownBase", "AliasChanged", "InvalidRevert", "EmptyUndo", "TooManyChanges"}
    tag = None
    for line in rust[rust.index("codes! {"):rust.index("unrecorded {", rust.index("codes! {"))].split("\n"):
        m = re.match(r"\s*(0x\w{4}) => \{", line)
        tag = int(m.group(1), 16) if m else tag
        m = re.match(r'\s*\w+ => "([^"]+)"', line)
        if not m or m.group(1) in known:
            continue
        code = m.group(1)
        detail, failing, note = None, None, None
        if tag == 0x0011:
            detail = {"dag": DOC_C0, "exact_parent_count": 32763, "required_bytes": 1048590, "limit": 1048576}
        elif tag == 0x0012:
            detail = {"nodes": [{"node": n, "B": b, "C": c} for n, b, c in trees[code]]}
        elif tag == 0x0013:
            reason = ["Revoked", "LeaseExpired", "NoGrant"].index(code.split(":")[1]) + 1
            cands = [{"grant": lease_id if reason == 2 else OID["g2"], "expires_at": 1800000000 if reason == 2 else None,
                      "revocations": [OID["r1"]] if reason == 1 else []}]
            detail = {"reason": reason, "candidates": cands if reason < 3 else []}
        elif code == "Malformed{framing}":
            failing, note = (0, None), "A frame that fails stage 1 has no OpId."
        elif code not in by_command:
            failing = (0, sha(b"example op: " + code.encode()))
        assert tag != 0x0010, code
        p = {"creating_key": KEY["K"].hex(), "request_id": rid(1000), "digest": sha(code.encode()).hex(), "repo": REPO.hex()}
        entry = failing is not None
        ex("receipt." + code, "codec", method="request.status", note=note, form="entry" if entry else None, reply=result(
            {"outcome": {"receipt": receipt(p, tag=tag, detail=detail, code=code, failing=failing, form=1 + entry)}}))


def uploads():
    m, p = params_of("C7", KEY["D2"], 40)
    raw = h(P5["commands"]["C7"]["request"])
    who = {"creating_key": p["creating_key"], "request_id": p["request_id"], "digest": p["digest"]}
    C = {"store": "store_C7"}
    begin = dict(who, total_bytes=str(len(raw)), part_count=1)
    broken = lambda code, id_="c2": error("AssemblyBroken:" + code, id_=id_)
    ex("write.begin", send=call("write.begin", begin), reply=result({"upload_id": 1, "received": 0}), **C)
    part = dict({"upload_id": 1}, **who, index=0, data=b64(raw))
    ex("write.part", before=["write.begin"], send=call("write.part", part, "c2"), reply=result({"received": 1}, "c2"), **C)
    done = dict({"upload_id": 1}, **who)
    B, Q = ["write.begin"], ["write.begin", "write.part"]
    ex("write.finish", before=Q, send=call("write.finish", done, "c3"), reply=at("c3", edit_answer(p)),
       volatile=[REF2], note="The answer of the same command in one message.", **C)
    ex("write.finish.again", before=Q + ["write.finish"], send=call("write.finish", done, "c4"),
       reply=error("UnknownUpload", id_="c4"), note="The assembly is gone. request.status tells the outcome.", **C)
    ex("write.finish.none", send=call("write.finish", dict(done, creating_key=KEY["K"].hex())), reply=error("UnknownUpload"))
    ex("write.part.none", send=call("write.part", dict(part, creating_key=KEY["K"].hex())), reply=error("UnknownUpload"))
    ex("write.begin.again", before=Q, send=call("write.begin", begin, "c3"), note="The same description: its progress.",
       reply=result({"upload_id": 1, "received": 1}, "c3"), **C)
    ex("write.part.repeat", before=Q, send=call("write.part", part, "c3"), reply=result({"received": 1}, "c3"), **C)
    ex("write.part.next-connection", before=B, connection="new", send=call("write.part", part), reply=error("UnknownUpload"),
       note="An assembly goes with its connection.", **C)
    ex("write.abort", before=B, send=call("write.abort", done, "c2"), reply=result({}, "c2"), **C)
    ex("write.abort.again", before=B + ["write.abort"], send=call("write.abort", done, "c3"),
       reply=error("UnknownUpload", id_="c3"), **C)
    ex("write.begin.next", before=B + ["write.abort"], send=call("write.begin", begin, "c3"),
       reply=result({"upload_id": 2, "received": 0}, "c3"), note="No number is used again.", **C)
    for id_, change, code, note in (
            ("gap", {"index": 1}, "Gap", "Not the next one, and beyond the last."),
            ("identity", {"digest": "0" * 64}, "IdentityChanged", None),
            ("base64", {"data": "Zh=="}, "InvalidBase64", None)):
        ex("write.part." + id_, before=B, send=call("write.part", dict(part, **change), "c2"), reply=broken(code), note=note, **C)
    ex("write.part.surrogate", before=B, reply=broken("InvalidBase64"), note="The assembler judges data, not the params.",
       raw=json.dumps(call("write.part", dict(part, data="?"), "c2")).replace('"?"', '"\\ud800"'), **C)
    ex("write.part.too-large", before=B, send=call("write.part", dict(part, data=""), "c2"), reply=broken("PartTooLarge"),
       fill={"send.params.data": {"zeros": 262145}}, note="One byte over 256 KiB.", **C)
    ex("write.part.past-total", before=B, send=call("write.part", dict(part, data=""), "c2"), reply=broken("PartTooLarge"),
       fill={"send.params.data": {"zeros": len(raw) + 1}}, note="One byte over the declared total.", **C)
    ex("write.part.extra", before=Q, send=call("write.part", dict(part, index=1, data="AA=="), "c3"),
       reply=broken("Gap", "c3"), note="The next index, but one part was declared.", **C)
    ex("write.part.changed", before=Q, send=call("write.part", dict(part, data=b64(raw[:-1] + b"\0")), "c3"),
       reply=broken("PartChanged", "c3"), **C)
    ex("write.part.after-broken", before=B + ["write.part.gap"], send=call("write.part", part, "c3"),
       reply=error("UnknownUpload", id_="c3"), note="The assembly went with the error.", **C)
    ex("write.finish.incomplete", before=B, send=call("write.finish", done, "c2"), reply=broken("Incomplete"), **C)
    ex("write.part.short", before=B, send=call("write.part", dict(part, data=""), "c2"), reply=result({"received": 1}, "c2"),
       note="Even an empty part is held.", **C)
    ex("write.finish.short", before=B + ["write.part.short"], send=call("write.finish", done, "c3"),
       reply=broken("Incomplete", "c3"), note="One part as declared, but not its bytes.", **C)

    two = dict(begin, total_bytes="262145", part_count=2)
    ex("write.two.begin", send=call("write.begin", two), reply=result({"upload_id": 1, "received": 0}), **C)
    ex("write.two.first", before=["write.two.begin"], send=call("write.part", dict(part, data="AA=="), "c2"),
       reply=result({"received": 1}, "c2"), note="One byte, where 262,144 belong.", **C)
    ex("write.two.last", before=["write.two.begin", "write.two.first"], reply=broken("PartTooLarge", "c3"),
       send=call("write.part", dict(part, index=1, data=""), "c3"), fill={"send.params.data": {"zeros": 262144}},
       note="Count and total would be right, but the last part's place is one byte.", **C)

    wide_ = lambda total, n: call("write.begin", dict(begin, total_bytes=str(total), part_count=n))
    ex("write.begin.widest", send=wide_(16777216, 64), reply=result({"upload_id": 1, "received": 0}), **C)
    ex("write.begin.65-parts", send=wide_(16777216, 65), reply=invalid("part_count", "Value"), **C)
    ex("write.begin.too-large", send=wide_(16777217, 65), reply=error("RequestTooLarge", {"limit": 16777216}), **C)
    ex("write.begin.parts", send=wide_(len(raw), 2), reply=invalid("part_count", "Value"), **C)
    ex("write.begin.empty", send=wide_(0, 0), reply=invalid("total_bytes", "Value"), **C)
    ex("write.begin.key", send=call("write.begin", dict(begin, creating_key=KEY["K"].hex())),
       reply=error("CreatingKeyMismatch", {"session_key": KEY["D2"].hex()}), **C)
    full = error("AssemblyLimit", {"limit": "Connection"}, "c2")
    ex("write.begin.second", before=B, send=call("write.begin", dict(begin, request_id=rid(41)), "c2"), note="W7.", reply=full, **C)
    ex("write.begin.other-total", before=B, send=dict(wide_(len(raw) + 1, 1), id="c2"), reply=full, note="W7.", **C)
    S = B + ["write.begin.second"]
    ex("write.part.after-second", before=S, send=call("write.part", part, "c3"), reply=result({"received": 1}, "c3"),
       note="The refused begin changed nothing.", **C)
    ex("write.finish.after-second", before=S + ["write.part.after-second"], send=call("write.finish", done, "c4"),
       reply=at("c4", edit_answer(p)), volatile=[REF2], **C)
    ex("write.begin.budget", limits={"assemblies_bytes": len(raw) - 1}, send=call("write.begin", begin),
       reply=error("AssemblyLimit", {"limit": "Host"}), **C)

    def whole(id_, raw, reply_, key="K", store="store_S", n=42, note=None, digest=None, **more):
        """A request in one part."""
        w = {"creating_key": KEY[key].hex(), "request_id": rid(n), "digest": digest or p5.digest(raw).hex()}
        ex(id_ + ".begin", store=store, send=call("write.begin", dict(w, total_bytes=str(len(raw)), part_count=1)),
           reply=result({"upload_id": 1, "received": 0}))
        ex(id_ + ".part", store=store, before=[id_ + ".begin"],
           send=call("write.part", dict({"upload_id": 1}, **w, index=0, data=b64(raw)), "c2"),
           reply=result({"received": 1}, "c2"))
        ex(id_, store=store, before=[id_ + ".begin", id_ + ".part"], note=note,
           send=call("write.finish", dict({"upload_id": 1}, **w), "c3"), reply=at("c3", reply_), **more)

    def negative(id_, vector, reply_, **k):
        whole(id_, h(P5["negative"][vector]["request"]), reply_, note="P5's negative vector %s." % vector, **k)

    negative("bytes.option", "N1", invalid("request.expected", "Variant"))
    negative("bytes.trailing", "N2", invalid("request", "Trailing"))
    negative("bytes.length", "N3", invalid("request", "Length"))
    negative("bytes.order", "N4", invalid("request", "Order"))
    negative("bytes.repeated", "N5", invalid("request", "Order"))
    negative("bytes.method-version", "N6", invalid("request.method_version", "Value"))
    negative("bytes.utf8", "N7", invalid("request", "Utf8"), key="D2", store="store_C7")
    negative("bytes.bound", "X1", invalid("request.node", "ReservedNode"))
    negative("bytes.alias", "X8", error("AliasReserved"))
    negative("bytes.splices", "X9", error("SplicesOutOfOrder", {"index": 1}), key="D2", store="store_C7")
    head = u16(1) + REPO
    command = lambda name, version=1, rest=b"": head + b"\1" + p5.string(name) + u16(version) + P + rest
    ver = p5.Bv(MAIN_ID, [OID["t0"]], p5.intent(1000))
    edit = lambda tail: command("doc.edit", 1, OID["c0"] + p5.enc_field("B", ver) + tail)
    for id_, body, reply_, note in (
            ("version", u16(2) + REPO + b"\1", invalid("request.version", "Value"), None),
            ("form", head + b"\3", invalid("request.form", "Variant"), None),
            ("method", command("doc.append"), error("MethodNotFound"), None),
            ("method-after-version", command("doc.append", 2), invalid("request.method_version", "Value"),
             "Two faults: the method is judged after the fields before the arguments."),
            ("method-after-length", command("doc.append")[:-1], invalid("request", "Length"), "Two faults: the author is cut."),
            ("merge", edit(b"\2"), invalid("request.merge", "Variant"), None),
            ("input", edit(b"\0\3"), invalid("request.input", "Variant"), None),
            ("whole", edit(b"\0\2" + p5.string("a")), invalid("request.input.whole", "Unsupported"), None),
            ("count", command("redo.ops", 1, bytes(16) + b"\xff" * 4 + OID["t0"] * 2), invalid("request", "Length"),
             "The count is judged before any item is read, so not the repeated head."),
            ("no-frames", head + b"\2" + u32(0), invalid("request", "Length"), None),
            ("digest", raw, error("DigestMismatch", {"computed": p5.digest(raw).hex()}), "Legal bytes under another digest.")):
        whole("bytes." + id_, body, reply_, key="D2", store="store_C7", note=note, digest="0" * 64 if id_ == "digest" else None)

    # A genesis entry, and an entry of two parts whose receipt has two pages.
    g = p5.signed_entry(REPO, [frame("g1")])
    q = dict(submit([frame("g1")], 43))
    whole("write.genesis", g, answer(receipt(q, [(OID["g1"], True)], form=2)), store="store_0", n=43,
          note="A signed entry by multipart.")
    n = 1025
    entry = p5.signed_entry(REPO, [frame("m1")] * n)
    unit = lp(frame("m1"))
    head = entry[:-len(unit) * n]
    q = {"creating_key": KEY["K"].hex(), "request_id": rid(34), "digest": p5.digest(entry).hex()}
    E = ["write.entry.begin", "write.entry.part-0", "write.entry.part-1", "write.entry"]
    ex(E[0], send=call("write.begin", dict(q, total_bytes=str(len(entry)), part_count=2)),
       reply=result({"upload_id": 1, "received": 0}), note="1,025 copies of m1, which the store has.")
    for i, (a, b) in enumerate(((0, 262144), (262144, len(entry)))):
        ex(E[1 + i], before=E[:1 + i], send=call("write.part", dict({"upload_id": 1}, **q, index=i, data=""), "c%d" % (i + 2)),
           fill={"send.params.data": {"head": b64(head), "unit": b64(unit), "times": n, "from": a, "to": b}},
           reply=result({"received": i + 1}, "c%d" % (i + 2)))
    r = receipt(dict(q, repo=REPO.hex()), [(OID["m1"], False)] * n, form=2)
    few = dict(r, ops=r["ops"][:1])
    ex(E[3], before=E[:3], send=call("write.finish", dict({"upload_id": 1}, **q), "c4"), reply=at("c4", answer(few)),
       repeat={"reply.result.outcome.receipt.ops": 1024}, note="Page 0 of the ops. The fingerprint covers both pages.")
    d = {"request_id": q["request_id"], "digest": q["digest"], "fingerprint": r["fingerprint"], "section": 1}
    ex("request.detail", before=E, send=call("request.detail", dict(d, page="1"), "c5"),
       reply=result({"content": {"ops": [{"op": OID["m1"].hex(), "new": False}]}}, "c5"))
    ex("request.detail.past-the-end", before=E, send=call("request.detail", dict(d, page="2"), "c5"),
       reply=invalid("page", "NoSuchPage", "c5"))

    # Frontiers.
    content = u32(1) + OID["t0"]
    f = {"digest": sha(content).hex(), "total_bytes": str(len(content)), "part_count": 1}
    ex("frontier.begin", send=call("frontier.begin", f), reply=result({"upload_id": 1, "received": 0}))
    fp = {"upload_id": 1, "index": 0, "data": b64(content)}
    F = ["frontier.begin", "frontier.part"]
    ex(F[1], before=F[:1], send=call("frontier.part", fp, "c2"), reply=result({"received": 1}, "c2"))
    v = version([OID["t0"]])
    ex("frontier.finish", before=F, send=call("frontier.finish", {"upload_id": 1}, "c3"), reply=result({"version": v}, "c3"),
       volatile=[REF])
    ex("frontier.abort", before=F[:1], send=call("frontier.abort", {"upload_id": 1}, "c2"), reply=result({}, "c2"))
    ex("frontier.part.gap", before=F[:1], send=call("frontier.part", dict(fp, index=1), "c2"), reply=broken("Gap"))
    ex("frontier.part.past-total", before=F[:1], send=call("frontier.part", dict(fp, data=""), "c2"), reply=broken("PartTooLarge"),
       fill={"send.params.data": {"zeros": len(content) + 1}})
    ex("frontier.finish.incomplete", before=F[:1], send=call("frontier.finish", {"upload_id": 1}, "c2"), reply=broken("Incomplete"))
    ex("frontier.part.other-kind", before=["write.begin"], send=call("frontier.part", fp, "c2"),
       reply=error("UnknownUpload", id_="c2"), note="A write's upload is no Frontier's. It goes on.", **C)
    ex("write.part.after-other-kind", before=["write.begin", "frontier.part.other-kind"], send=call("write.part", part, "c3"),
       reply=result({"received": 1}, "c3"), **C)
    wide_ = lambda heads, n: call("frontier.begin", dict(f, total_bytes=str(4 + 32 * heads), part_count=n))
    ex("frontier.begin.length", send=call("frontier.begin", dict(f, total_bytes="35")), reply=invalid("total_bytes", "Value"))
    ex("frontier.begin.widest", send=wide_(524287, 64), reply=result({"upload_id": 1, "received": 0}))
    ex("frontier.begin.too-wide", send=wide_(524288, 65), reply=error("FrontierTooWide", {"limit": 524287}))
    low, high = sorted([OID["t0"], OID["m1"]])
    for id_, data, reply_ in (("digest", u32(1) + OID["c0"], None), ("count", u32(2) + OID["t0"], invalid("heads", "Mismatch")),
                              ("order", u32(2) + high + low, invalid("heads[1]", "Order"))):
        g = dict(f, total_bytes=str(len(data)), digest=f["digest"] if id_ == "digest" else sha(data).hex())
        ex("frontier.%s.begin" % id_, send=call("frontier.begin", g), reply=result({"upload_id": 1, "received": 0}))
        ex("frontier.%s.part" % id_, before=["frontier.%s.begin" % id_], reply=result({"received": 1}, "c2"),
           send=call("frontier.part", dict(fp, data=b64(data)), "c2"))
        ex("frontier.finish.%s" % id_, before=["frontier.%s.begin" % id_, "frontier.%s.part" % id_],
           send=call("frontier.finish", {"upload_id": 1}, "c3"),
           reply=at("c3", reply_ or error("DigestMismatch", {"computed": sha(data).hex()})))
    use = {"params.frontier_ref": "frontier.finish#reply.result.version.frontier_ref"}
    ex("frontier.heads", before=F + ["frontier.finish"], use=use, reply=result({"heads": [OID["t0"].hex()]}, "c4"),
       send=call("frontier.heads", {"frontier_ref": v["frontier_ref"], "page": 0}, "c4"))
    ex("frontier.heads.expired", send=call("frontier.heads", {"frontier_ref": "0" * 32, "page": 0}),
       reply=error("FrontierRefExpired"))

    n = 8193
    heads = [i.to_bytes(32, "big") for i in range(1, n + 1)]
    content = u32(n) + b"".join(heads)
    f = {"digest": sha(content).hex(), "total_bytes": str(len(content)), "part_count": 2}
    T = ["frontier.two.begin", "frontier.two.part-0", "frontier.two.part-1", "frontier.two.finish"]
    ex(T[0], send=call("frontier.begin", f), reply=result({"upload_id": 1, "received": 0}), note="The heads 1 to 8,193.")
    for i, (a, b) in enumerate(((0, 262144), (262144, len(content)))):
        ex(T[1 + i], before=T[:1 + i], send=call("frontier.part", {"upload_id": 1, "index": i, "data": ""}, "c%d" % (i + 2)),
           fill={"send.params.data": {"head": b64(u32(n)), "ids": n, "from": a, "to": b}},
           reply=result({"received": i + 1}, "c%d" % (i + 2)))
    v = version(heads)
    ex(T[3], before=T[:3], send=call("frontier.finish", {"upload_id": 1}, "c4"), reply=result({"version": v}, "c4"),
       volatile=[REF], note="Over 64 heads, so they are not listed.")
    use = {"params.frontier_ref": "frontier.two.finish#reply.result.version.frontier_ref"}
    ex("frontier.heads.last", before=T, use=use, reply=result({"heads": [heads[-1].hex()]}, "c5"),
       send=call("frontier.heads", {"frontier_ref": v["frontier_ref"], "page": 8}, "c5"))
    ex("frontier.heads.past-the-end", before=T, use=use, reply=invalid("page", "NoSuchPage", "c5"),
       send=call("frontier.heads", {"frontier_ref": v["frontier_ref"], "page": 9}, "c5"))
    ex("frontier.two.read", before=T, use={"params.at.frontier_ref": use["params.frontier_ref"]},
       send=call("tree.list", {"branch": MAIN, "at": {"frontier_ref": v["frontier_ref"]}, "parent": ROOT}, "c5"),
       reply=error("UnknownBase", id_="c5"), note="Registering checks nothing against the store. A read does.")


def history_row(id_, payload, parents, auth_deps, intent, author=P, signer="K", grant="gH"):
    return {"op_id": id_.hex(), "branch": MAIN, "author": author.hex(), "signer": KEY[signer].hex(), "grant": OID[grant].hex(),
            "intent": intent.hex(), "received_ms_local": "1796428800001", "parents": [x.hex() for x in parents],
            "auth_deps": [x.hex() for x in auth_deps], "payload": payload, "more": False}


def reads():
    tree = version([OID["m1"]])
    doc = version([OID["t0"], OID["m1"]])
    c0, m1 = OID["c0"].hex(), OID["m1"].hex()
    node = lambda n, name: {"id": OID[n].hex(), "parent": ROOT, "name": name, "kind": "doc"}
    a, n_ = node("m1", "a.md"), node("c0", "notes.md")
    ls = {"branch": MAIN, "at": "tip", "parent": ROOT}
    ex("tree.list", send=call("tree.list", ls), reply=result({"version": tree, "nodes": [a, n_]}), volatile=[REF],
       note="By name bytes: a.md, then notes.md.")
    ex("tree.list.empty", send=call("tree.list", dict(ls, parent=TRASH)), reply=result({"version": tree, "nodes": []}),
       volatile=[REF], note="A listing with no row is one page.")
    ex("tree.list.unknown-parent", send=call("tree.list", dict(ls, parent=OID["g1"].hex())), volatile=[REF],
       reply=result({"version": tree, "nodes": []}), note="An ID that the tree does not hold has no children.")
    position = lambda name, id_: bytes([len(name)]) + name + id_
    tok = page("tree.list", ls, tree["fingerprint"], position(b"notes.md", OID["c0"]))
    one = {"page_rows": 1}
    ex("tree.list.page-1", limits=one, send=call("tree.list", ls), volatile=[REF],
       reply=result({"version": tree, "nodes": [a], "next": tok}))
    use = {"params.at.frontier_ref": "tree.list.page-1#reply.result.version.frontier_ref"}
    ex("tree.list.page-2", limits=one, before=["tree.list.page-1"], use=use, volatile=[REF],
       send=call("tree.list", dict(ls, at={"frontier_ref": tree["frontier_ref"]}, page=tok), "c2"),
       reply=result({"version": tree, "nodes": [n_]}, "c2"))
    ex("tree.list.page-2.by-heads", limits=one, volatile=[REF], note="The token needs no ref, only the version.",
       send=call("tree.list", dict(ls, at={"frontier": [m1]}, page=tok)), reply=result({"version": tree, "nodes": [n_]}))
    heads = {"frontier": [m1]}
    bad = bytearray(base64.b64decode(tok))
    bad[40] ^= 1
    bad = b64(bytes(bad))
    token_ = invalid("page", "Token")
    ex("page.at-tip", send=call("tree.list", dict(ls, page=tok)), reply=invalid("at", "Value"))
    ex("page.at-tip.damaged", send=call("tree.list", dict(ls, page=bad)), reply=invalid("at", "Value"),
       note="Two faults: at comes before the token.")
    ex("page.damaged", send=call("tree.list", dict(ls, at=heads, page=bad)), reply=token_)
    ex("page.damaged.expired", send=call("tree.list", dict(ls, at={"frontier_ref": "0" * 32}, page=bad)),
       reply=error("FrontierRefExpired"), note="Two faults: at is resolved before the token.")
    ex("page.other-query", send=call("tree.list", dict(ls, at=heads, parent=TRASH, page=tok)), reply=token_)
    ex("page.other-version", send=call("tree.list", dict(ls, at={"frontier": [c0]}, page=tok)), reply=token_)
    ex("page.other-kind", send=call("tree.list", dict(ls, at=heads, page=token(3, bytes(44)))), reply=token_)
    ex("page.no-such-row", reply=token_, note="All else agrees, but no row is there.",
       send=call("tree.list", dict(ls, at=heads, page=page("tree.list", ls, tree["fingerprint"], position(b"b.md", OID["c0"])))))
    gone = version([sha(b"a head the store lost")])
    lost = page("tree.list", ls, gone["fingerprint"], position(b"a.md", OID["m1"]))
    ex("page.frontier-unknown", reply=error("PageCursorInvalid:FrontierUnknown"),
       send=call("tree.list", dict(ls, at={"frontier": gone["heads"]}, page=lost)))
    ex("at.unknown-base", send=call("tree.list", dict(ls, at={"frontier": gone["heads"]})), reply=error("UnknownBase"))
    ex("at.expired", send=call("tree.list", dict(ls, at={"frontier_ref": "0" * 32})), reply=error("FrontierRefExpired"))
    ex("at.unknown-anchor", send=call("tree.list", dict(ls, at={"anchor": c0})), reply=error("UnknownAnchor"))
    ac2, ac3 = NEW["anchors"]
    ex("at.other-branch", before=["anchor.create.at-t0"], reply=error("AnchorBranchMismatch", {"branch": MAIN}, "c2"),
       send=call("tree.list", dict(ls, branch="42" * 16, at={"anchor": ac2.hex()}), "c2"))
    ac1 = P5["commands"]["AC1"]["built_ops"][0]["op_id"]
    ex("at.empty-anchor", before=["anchor.create"], send=call("tree.list", dict(ls, at={"anchor": ac1}), "c2"),
       reply=result({"version": version([]), "nodes": []}, "c2"), volatile=[REF], note="The anchor names the empty version.")

    r = {"branch": MAIN, "at": "tip", "root": "root", "components": ["a.md"]}
    ex("tree.resolve", send=call("tree.resolve", r), volatile=[REF], reply=result({"version": tree, "id": m1, "kind": "doc"}))
    ex("tree.resolve.root", send=call("tree.resolve", dict(r, components=[])), volatile=[REF],
       reply=result({"version": tree, "id": ROOT, "kind": "dir"}))
    ex("tree.resolve.trash", before=["tree.delete"], send=call("tree.resolve", dict(r, root="trash"), "c2"), volatile=[REF],
       reply=result({"version": version([NEW["trashed"]]), "id": m1, "kind": "doc"}, "c2"))
    vol = ["error.data.detail.version.frontier_ref"]
    ex("tree.resolve.not-found", send=call("tree.resolve", dict(r, components=["b.md"])), volatile=vol,
       reply=error("PathNotFound", {"version": tree, "parent": ROOT, "component": 0}))
    ex("tree.resolve.not-a-directory", send=call("tree.resolve", dict(r, components=["a.md", "x"])), volatile=vol,
       reply=error("PathNotADirectory", {"version": tree, "parent": m1, "component": 1}))
    ex("tree.resolve.invalid", send=call("tree.resolve", dict(r, components=["a.md", ".."])),
       reply=error("InvalidPath", {"component": 1}))
    ex("tree.resolve.invalid.unknown-base", reply=error("InvalidPath", {"component": 0}),
       send=call("tree.resolve", dict(r, at={"frontier": gone["heads"]}, components=[""])),
       note="Two faults: the path is judged before the version.")
    two = version([NEW["twin_version"]])
    amb = {"branch": MAIN, "version": two, "parent": ROOT, "component": 0, "name": "a.md"}
    both = sorted([{"id": m1, "kind": "doc"}, {"id": NEW["twin"].hex(), "kind": "doc"}], key=lambda c: c["id"])
    twins = ["twin.rename", "twin.create", "twin.undo"]
    ex("tree.resolve.ambiguous", before=twins, send=call("tree.resolve", r, "c4"), volatile=vol,
       reply=error("AmbiguousPath", dict(amb, candidates=both), "c4"))
    tok2 = page("tree.resolve", r, two["fingerprint"], u32(0) + h(both[1]["id"]))
    ex("tree.resolve.ambiguous.page-1", before=twins, limits=one, send=call("tree.resolve", r, "c4"), volatile=vol,
       reply=error("AmbiguousPath", dict(amb, candidates=both[:1], next=tok2), "c4"))
    use = {"params.at.frontier_ref": "tree.resolve.ambiguous.page-1#reply.error.data.detail.version.frontier_ref"}
    ex("tree.resolve.ambiguous.page-2", before=twins + ["tree.resolve.ambiguous.page-1"], limits=one, use=use, volatile=vol,
       send=call("tree.resolve", dict(r, at={"frontier_ref": two["frontier_ref"]}, page=tok2), "c5"),
       reply=error("AmbiguousPath", dict(amb, candidates=both[1:]), "c5"))

    v = {"branch": MAIN, "at": "tip", "scope": {"doc": c0}}
    run = lambda off, n: {"op": OID["t0"].hex(), "offset": off, "len": n, "author": P.hex()}
    part = {"doc": {"doc": c0, "text": "ab", "runs": [run(0, 2)]}}
    nodes = sorted([a, n_], key=lambda x: x["id"])
    ex("view.get.doc", send=call("view.get", v), volatile=[REF], reply=result({"version": doc, "parts": [part]}))
    ex("view.get.tree", send=call("view.get", dict(v, scope="tree")), volatile=[REF],
       reply=result({"version": tree, "parts": [{"tree": nodes}]}))
    ex("view.get.empty-tree", before=["anchor.create"], send=call("view.get", dict(v, at={"anchor": ac1}, scope="tree"), "c2"),
       volatile=[REF], reply=result({"version": version([]), "parts": [{"tree": []}]}, "c2"), note="An empty tree still has its part.")
    empty = {"doc": {"doc": m1, "text": "", "runs": []}}
    two_ = [x for _, x in sorted([(c0, part), (m1, empty)], key=lambda x: x[0])]
    ex("view.get.docs", send=call("view.get", dict(v, scope={"docs": sorted([c0, m1])})), volatile=[REF],
       reply=result({"version": doc, "parts": two_}), note="An empty document still has its part.")
    ex("view.get.repository", send=call("view.get", dict(v, scope="repository")), volatile=[REF],
       reply=result({"version": doc, "parts": [{"tree": nodes}] + two_}))
    ex("view.get.no-docs", send=call("view.get", dict(v, scope={"docs": []})), volatile=[REF], note="W13.",
       reply=result({"version": tree, "parts": []}))
    ex("view.get.unknown-doc", send=call("view.get", dict(v, scope={"doc": OID["g1"].hex()})), volatile=[REF],
       note="A document that the version does not hold reads as empty.",
       reply=result({"version": tree, "parts": [{"doc": {"doc": OID["g1"].hex(), "text": "", "runs": []}}]}))
    ex("view.get.too-wide", limits={"held_heads": 1}, send=call("view.get", v), reply=error("ResourceExhausted:Versions"),
       note="The version has two heads.")
    use = {"params.at.frontier_ref": "tree.list#reply.result.version.frontier_ref"}
    ex("at.evicted", before=["tree.list", "view.get.doc"], limits={"held_heads": 2}, use=use, reply=error("FrontierRefExpired", id_="c3"),
       send=call("tree.list", dict(ls, at={"frontier_ref": tree["frontier_ref"]}), "c3"),
       note="The second read's two heads took the place of the first's one.")
    tok3 = page("view.get", v, doc["fingerprint"], b"\1" + OID["c0"] + u32(1))
    ex("view.get.page-1", "codec", send=call("view.get", v), note="A page cut inside a run.",
       reply=result({"version": doc, "parts": [{"doc": {"doc": c0, "text": "a", "runs": [run(0, 1)]}}], "next": tok3}))
    ex("view.get.page-2", "codec", send=call("view.get", dict(v, at={"frontier": doc["heads"]}, page=tok3)),
       reply=result({"version": doc, "parts": [{"doc": {"doc": c0, "text": "b", "runs": [run(1, 1)]}}]}))
    out = {"doc": {"doc": c0, "text": "ab"}}
    ex("view.checkout", send=call("view.checkout", v), volatile=[REF], reply=result({"version": doc, "parts": [out]}))
    ex("view.checkout.tree", send=call("view.checkout", dict(v, scope="tree")), volatile=[REF],
       reply=result({"version": tree, "parts": [{"tree": nodes}]}))
    all_ = dict(v, scope="repository")
    tok3 = page("view.checkout", all_, doc["fingerprint"], b"\0" + h(nodes[1]["id"]))
    ex("view.checkout.page-1", "codec", send=call("view.checkout", all_), note="A page cut between two nodes of the tree.",
       reply=result({"version": doc, "parts": [{"tree": nodes[:1]}], "next": tok3}))
    ex("view.checkout.page-2", "codec", send=call("view.checkout", dict(all_, at={"frontier": doc["heads"]}, page=tok3)),
       reply=result({"version": doc, "parts": [{"tree": nodes[1:]}, {"doc": {"doc": m1, "text": ""}}, out]}))

    hist = {"branch": MAIN, "at": "tip", "doc": c0}
    t0 = history_row(OID["t0"], {"insert": {"pos": 0, "text": "ab"}}, [], [OID["c0"]], p5.intent(7), signer="D1", grant="g1")
    assert t0["intent"] == LG.op["t0"]["intent"].hex() and t0["signer"] == LG.op["t0"]["signer"].hex()
    bare = {k: v for k, v in t0.items() if k != "received_ms_local"}
    ex("history.list", send=call("history.list", hist), reply=result({"version": doc, "rows": [bare]}),
       limits={"clock": None}, volatile=[REF], note="The store's host has no clock.")
    ex("history.list.filter", send=call("history.list", dict(hist, filter={"author": p5.actor("E").hex()})), volatile=[REF],
       reply=result({"version": doc, "rows": []}), note="No row matches: one empty page.")
    timed = lambda n: [REF] + ["result.rows[%d].received_ms_local" % i for i in range(n)]
    ex("history.list.intent", send=call("history.list", dict(hist, filter={"intent": t0["intent"]})), volatile=timed(1),
       reply=result({"version": doc, "rows": [t0]}))
    undo, redo = NEW["undo"], NEW["redo"]
    made_ = {e["id"]: e["send"]["params"] for e in EXAMPLES if e["id"] in ("undo.intent", "redo.ops.done", "doc.edit.delete")}
    rows = [t0, history_row(undo, {"undo": {"target_author": P.hex(), "target_intent": t0["intent"]}}, [OID["t0"]], [OID["gH"]],
                            h(made_["undo.intent"]["intent"])),
            history_row(redo, {"revert": {"targets": [undo.hex()]}}, [undo], [], h(made_["redo.ops.done"]["intent"]))]
    K = ["undo.intent", "redo.ops.done"]
    hv = version([redo, OID["m1"]])
    ex("history.list.kinds", before=K, send=call("history.list", hist, "c3"), volatile=timed(3),
       reply=result({"version": hv, "rows": rows}, "c3"))
    order = lambda height, id_, field=0, offset=0: u64(height) + id_ + bytes([field]) + u32(offset)
    toks = [page("history.list", hist, hv["fingerprint"], order(3, undo)), page("history.list", hist, hv["fingerprint"], order(4, redo))]
    ex("history.list.page-1", before=K, limits=one, send=call("history.list", hist, "c3"), volatile=timed(1),
       reply=result({"version": hv, "rows": rows[:1], "next": toks[0]}, "c3"))
    ex("history.list.page-2", before=K, limits=one, volatile=timed(1), note="An empty filter is none, also for the token.",
       send=call("history.list", dict(hist, at={"frontier": hv["heads"]}, filter={}, page=toks[0]), "c3"),
       reply=result({"version": hv, "rows": rows[1:2], "next": toks[1]}, "c3"))
    cut = history_row(built("C6")[0], {"delete": {"pos": 1, "len": 1}}, [OID["t0"]], [OID["g7"]],
                      h(made_["doc.edit.delete"]["intent"]), p5.actor("U1"), "D4", "g7")
    x = history_row(OID["tX"], {"insert": {"pos": 0, "text": "X"}}, [OID["t0"]], [], LG.op["tX"]["intent"], signer="D1", grant="g1")
    ex("history.list.delete", store="store_C6", before=["doc.edit.delete"], send=call("history.list", hist, "c2"), volatile=timed(3),
       reply=result({"version": version(built("C6")), "rows": [t0, x, cut]}, "c2"))
    f1 = dict(t0, payload={"insert": {"pos": 0, "text": "a"}}, more=True)
    f2 = dict(t0, auth_deps=[], payload={"insert": {"pos": 0, "text": "b"}})
    tok4 = page("history.list", hist, doc["fingerprint"], order(2, OID["t0"], 2, 1))
    ex("history.list.fragment-1", "codec", send=call("history.list", hist), note="One row in two fragments.",
       reply=result({"version": doc, "rows": [f1], "next": tok4}))
    ex("history.list.fragment-2", "codec", send=call("history.list", dict(hist, at={"frontier": doc["heads"]}, page=tok4)),
       reply=result({"version": doc, "rows": [f2]}))

    anchors = {"branch": MAIN, "at": "tip"}
    av = version([ac2])
    arow = lambda id_, message: {"id": id_.hex(), "name": "at-t0", "message": message, "frontier": version([OID["t0"]])}
    avol = [REF, "result.anchors[0].frontier.frontier_ref"]
    ex("anchor.list", before=["anchor.create.at-t0"], send=call("anchor.list", anchors, "c2"), volatile=avol,
       reply=result({"version": av, "anchors": [arow(ac2, "")]}, "c2"))
    ex("anchor.list.empty", send=call("anchor.list", dict(anchors, name="")), volatile=[REF],
       reply=result({"version": version([OID["gH"]]), "anchors": []}), note="No anchor has an empty name.")
    ex("anchor.list.too-wide", before=["anchor.create.at-t0"], limits={"held_heads": 1}, send=call("anchor.list", anchors, "c2"),
       reply=error("ResourceExhausted:Versions", id_="c2"), note="W8: the version and the first row's do not fit together.")
    named = dict(anchors, name="at-t0")
    A = ["anchor.create.at-t0", "anchor.create.same-name"]
    av = version([ac2, ac3])
    first, second = sorted([(ac2, ""), (ac3, "again")])
    tok5 = page("anchor.list", named, av["fingerprint"], u64(3) + second[0])
    ex("anchor.list.page-1", before=A, limits=one, send=call("anchor.list", named, "c3"), volatile=avol,
       reply=result({"version": av, "anchors": [arow(*first)], "next": tok5}, "c3"), note="Two anchors share the name.")
    use = {"params.at.frontier_ref": "anchor.list.page-1#reply.result.version.frontier_ref"}
    ex("anchor.list.page-2", before=A + ["anchor.list.page-1"], limits=one, use=use, volatile=avol,
       send=call("anchor.list", dict(named, at={"frontier_ref": av["frontier_ref"]}, page=tok5), "c4"),
       reply=result({"version": av, "anchors": [arow(*second)]}, "c4"))

    grants = grant_rows()
    gv = version([OID["gH"]])
    vol = [REF, "result.governance.frontier_ref"]
    ex("identity.grants", send=call("identity.grants", {"at": "tip"}), volatile=vol,
       reply=result({"version": gv, "governance": gv, "rows": [grants["g1"], grants["gH"]]}))
    ex("identity.grants.key", send=call("identity.grants", {"at": "tip", "grantee": KEY["K"].hex()}), volatile=vol,
       reply=result({"version": gv, "governance": gv, "rows": [grants["gH"]]}))
    ex("identity.grants.at", send=call("identity.grants", {"at": {"frontier": [c0]}}), volatile=vol, note="c0 depends on g1.",
       reply=result({"version": version([OID["c0"]]), "governance": version([OID["g1"]]), "rows": [grants["g1"]]}))
    q = {"at": "tip"}
    tok6 = page("identity.grants", q, gv["fingerprint"], order(1, OID["gH"]))
    ex("identity.grants.empty-too-wide", limits={"held_heads": 1},
       send=call("identity.grants", {"at": {"frontier": [c0]}, "grantee": KEY["K"].hex()}),
       reply=error("ResourceExhausted:Versions"), note="The empty page still needs c0 and g1.")
    ex("identity.grants.page-1", limits=one, send=call("identity.grants", q), volatile=vol,
       reply=result({"version": gv, "governance": gv, "rows": [grants["g1"]], "next": tok6}))
    ex("identity.grants.page-2", limits=one, send=call("identity.grants", {"at": {"frontier": gv["heads"]}, "page": tok6}),
       volatile=vol, reply=result({"version": gv, "governance": gv, "rows": [grants["gH"]]}))
    listed = json.loads(json.dumps(grants["g2"]))
    who = [("A%d" % i, k, k) for i, k in enumerate(("agent", "external editor", "plugin", "peer"))]
    listed["payload"]["grant"]["authors"] = [
        {"actor": p5.actor(a).hex(), "kind": k.replace(" ", "_"), "label": k} for a, k, _ in who]
    g = LG.op["g2"]["grant_fields"]
    made_up = sha(p5.TAG_OP_ID + p5.op_body(REPO, b"\0", MAIN_ID, KEY["R"], ROOT_ACTOR, None, LG.op["g2"]["intent"], [], [], p5.grant_payload(
        g["grantee"], who, g["main"], g["proposals"], g["caps"], g["lease"], g["enrolment"], g["label"])))
    listed["op_id"] = made_up.hex()
    rv = version([made_up, OID["g4"], OID["r1"], OID["r3"]])
    flat = sorted([listed] + [grants[n] for n in ("g2", "g3", "g4")], key=lambda r: r["op_id"])
    flat += sorted([grants["r1"], grants["r3"]], key=lambda r: r["op_id"])
    assert {x for r in flat for x in r["parents"]} <= {r["op_id"] for r in flat}
    ex("identity.grants.kinds", "codec", send=call("identity.grants", q), note="The other forms of a grant and a revocation.",
       reply=result({"version": rv, "governance": rv, "rows": flat}))

    main_ = {"branch": MAIN, "name": "main", "more": False}
    ex("branch.alias.list", send=call("branch.alias.list", {}), reply=result({"aliases": [main_]}))
    draft = {"branch": "42" * 16, "name": "draft", "more": False}
    rows_ = lambda *r: sha(b"".join(p5.string(n) + b for n, b in r))
    tok7 = token(3, rows_(("draft", b"\x42" * 16), ("main", bytes(16))) + u64(1) + u32(0))
    ex("branch.alias.list.two", before=["branch.alias.put"], send=call("branch.alias.list", {}, "c2"),
       reply=result({"aliases": [draft, main_]}, "c2"))
    ex("branch.alias.list.row-1", before=["branch.alias.put"], limits=one, send=call("branch.alias.list", {}, "c2"),
       reply=result({"aliases": [draft], "next": tok7}, "c2"))
    ex("branch.alias.list.row-2", before=["branch.alias.put"], limits=one, send=call("branch.alias.list", {"page": tok7}, "c2"),
       reply=result({"aliases": [main_]}, "c2"))
    f2 = h(P5["alias_fingerprints"]["F2"]["fingerprint"])
    tok8 = token(3, f2 + u64(1) + u32(2))
    ex("branch.alias.list.page-1", "codec", send=call("branch.alias.list", {}), note="P5's table F2, cut inside the name draft.",
       reply=result({"aliases": [{"branch": "43" * 16, "name": "Zeta", "more": False},
                                 {"branch": "42" * 16, "name": "dr", "more": True}], "next": tok8}))
    ex("branch.alias.list.page-2", "codec", send=call("branch.alias.list", {"page": tok8}),
       reply=result({"aliases": [{"branch": "42" * 16, "name": "aft", "more": False}, main_]}))
    ex("branch.alias.list.changed", send=call("branch.alias.list", {"page": tok8}),
       reply=error("PageCursorInvalid:AliasesChanged"))
    ex("branch.alias.list.damaged", send=call("branch.alias.list", {"page": tok}), reply=token_, note="A read page's token.")
    ex("branch.alias.resolve", send=call("branch.alias.resolve", {"name": "main"}), reply=result({"branch": MAIN}))
    ex("branch.alias.resolve.none", send=call("branch.alias.resolve", {"name": "draft"}), reply=result({}))

    inc = {"branch": MAIN, "at": {"frontier": [c0]}, "ops": [c0, m1, "0" * 64, OID["g1"].hex()]}
    ex("view.inclusion", send=call("view.inclusion", inc), volatile=[REF], note="The last op is a grant, which no branch shows.",
       reply=result({"version": version([OID["c0"]]), "answers": [
           {"state": "included", "visible": True}, {"state": "committed_after", "visible": True},
           {"state": "unknown", "visible": False}, {"state": "included", "visible": False}]}))


def grant_rows():
    kinds = {v: k.replace(" ", "_") for k, v in p5.KIND.items()}
    out = {}
    for n in ("g1", "g2", "g3", "g4", "gH", "r1", "r3"):
        o = LG.op[n]
        row = {"op_id": OID[n].hex(), "signer": o["signer"].hex(), "intent": o["intent"].hex(),
               "parents": [x.hex() for x in o["parents"]], "auth_deps": [x.hex() for x in o["auth_deps"]]}
        if n[0] == "r":
            row["payload"] = {"revocation": {"grant": o["revokes"].hex(), "reason": {1: "revoked", 2: "lease_expired"}[BODIES[n][-1]]}}
        else:
            g = o["grant_fields"]
            p = g["proposals"]
            grant = {"grantee": g["grantee"].hex(), "authors": [{"actor": a.hex(), "kind": kinds[k], "label": lb}
                                                                for a, k, lb in g["authors"]],
                     "main": bool(g["main"]), "proposals": p if isinstance(p, str) else {"list": [x.hex() for x in p]},
                     "caps": g["caps"], "lease_term": str(g["lease"])}
            if g["enrolment"]:
                grant["enrolment"] = g["enrolment"].hex()
            row["payload"] = {"grant": dict(grant, label=g["label"])}
        row["more"] = False
        out[n] = row
    return out


def snapshot(sub, v, parts, bytes_, cur, first=1):
    """A whole snapshot's pushes."""
    m = lambda i: {"subscription": sub, "message": str(first + i)}
    n = len(parts)
    return [push("snapshot.begin", **m(0), version=v)] + [
        push("snapshot.part", **m(1 + i), part=i, content=c) for i, c in enumerate(parts)] + [
        push("snapshot.end", **m(1 + n), parts=n, bytes=str(bytes_), cursor=cur, fingerprint=v["fingerprint"])]


def change(sub, first, parts, cur, v):
    """A whole commit's pushes."""
    m = lambda i: {"subscription": sub, "message": str(first + i)}
    n = len(parts)
    return [push("stream.part", **m(i), part=i, content=c) for i, c in enumerate(parts)] + [
        push("commit.end", **m(n), parts=n, cursor=cur, version=v)]


def streams():
    W = 2097152
    C = {"store": "store_C7"}
    c0 = OID["c0"]
    before = [[OID[n]] for n in ("g1", "g4", "c0", "t0")]
    v0 = version([OID["t0"]])
    run = {"op": OID["t0"].hex(), "offset": 0, "len": 2, "author": P.hex()}
    text = {"text": {"text": "ab", "runs": [run]}}
    cur0 = cursor(before, v0, c0)
    open_ = {"branch": MAIN, "scope": {"doc": c0.hex()}, "window_bytes": W}
    begun = lambda n=1, w=W, id_="c1": result({"subscription": n, "window_bytes": w}, id_)
    svol = ["pushes[0].params.version.frontier_ref", "pushes[2].params.cursor"]
    end = lambda i: ["pushes[%d].params.cursor" % i, "pushes[%d].params.version.frontier_ref" % i]
    size0 = 1024 + 32 + 128 + 2 + 72
    whole = snapshot(1, v0, [text], size0, cur0)
    ex("stream.open.doc", send=call("stream.open", open_), reply=begun(), volatile=svol, pushes=whole,
       note="The store's four ops were delivered one by one, so the cut is after commit 4.", **C)
    _, p = params_of("C7", KEY["D2"], 1)
    ops = built("C7")
    v1 = version(ops)
    cur1 = cursor(before + [ops], v1, c0)
    insert = {"pos": 1, "op": ops[1].hex(), "offset": 0, "len": 1, "author": P.hex(), "text": "\U0001f642"}
    edits = {"text": [{"delete": {"pos": 1, "len": 1}}, {"insert": insert}]}
    size1 = 1024 + 2 * 32 + 128 + 104 + 104 + 4
    O = ["stream.open.doc"]
    ex("stream.commit", before=O, send=call("doc.edit", p, "c2"), reply=at("c2", edit_answer(p)), volatile=[REF2] + end(1),
       pushes=change(1, 4, [edits], cur1, v1), note="Its staged size is %d." % size1, **C)
    open_cursor = "stream.open.doc#pushes[2].params.cursor"
    use = {"params.applied_cursor": open_cursor}
    ack = {"subscription": 1, "consumed_message": "3"}
    done = lambda id_="c2": result({}, id_)
    ahead = lambda sent, id_="c2": error("InvalidAck", {"sent": sent}, id_)
    ex("stream.ack", before=O, use=use, send=call("stream.ack", dict(ack, applied_cursor=cur0), "c2"), reply=done(), **C)
    ex("stream.ack.credit-only", before=O, send=call("stream.ack", dict(ack, consumed_message="2"), "c2"), reply=done(), **C)
    ex("stream.ack.lower", before=O + ["stream.ack"], send=call("stream.ack", dict(ack, consumed_message="1"), "c3"),
       reply=done("c3"), note="It adds nothing.", **C)
    ex("stream.ack.ahead", before=O, send=call("stream.ack", dict(ack, consumed_message="4"), "c2"), reply=ahead("3"), **C)
    ex("stream.ack.cursor-early", before=O, use=use, reply=ahead("3"), note="The snapshot's end is not consumed yet.",
       send=call("stream.ack", dict(ack, consumed_message="2", applied_cursor=cur0), "c2"), **C)
    ex("stream.ack.commit", before=O + ["stream.commit"], use={"params.applied_cursor": "stream.commit#pushes[1].params.cursor"},
       send=call("stream.ack", dict(ack, consumed_message="5", applied_cursor=cur1), "c3"), reply=done("c3"), **C)
    ex("stream.ack.cursor-damaged", before=O, send=call("stream.ack", dict(ack, applied_cursor=b64(b"\1\1" + bytes(217))), "c2"),
       reply=invalid("applied_cursor", "Token", "c2"), **C)
    ex("stream.ack.no-subscription", send=call("stream.ack", ack), reply=invalid("subscription", "Value"), **C)
    ex("stream.close", before=O, send=call("stream.close", {"subscription": 1}, "c2"), reply=done(), **C)
    S = O + ["stream.close"]
    ex("stream.close.again", before=S, send=call("stream.close", {"subscription": 1}, "c3"), reply=done("c3"), **C)
    ex("stream.close.none", send=call("stream.close", {"subscription": 1}), reply=invalid("subscription", "Value"), **C)
    ex("stream.ack.closed", before=S, send=call("stream.ack", dict(ack, consumed_message="9"), "c3"), reply=done("c3"),
       note="The subscription has ended, so nothing is checked.", **C)
    ex("stream.open.next", before=S, send=call("stream.open", open_, "c3"), reply=begun(2, W, "c3"), volatile=svol,
       pushes=snapshot(2, v0, [text], size0, cur0), note="No number is used again.", **C)

    resume = {"branch": MAIN, "scope": {"doc": c0.hex()}, "cursor": cur0, "frontier_fingerprint": v0["fingerprint"],
              "window_bytes": W}
    use = {"params.cursor": open_cursor}
    ex("stream.resume", before=S, use=use, send=call("stream.resume", resume, "c3"), reply=begun(2, W, "c3"),
       note="Nothing was committed after the cursor, so nothing is pushed.", **C)
    ex("stream.ack.resume-zero", before=S + ["stream.resume"], use={"params.applied_cursor": open_cursor},
       send=call("stream.ack", {"subscription": 2, "consumed_message": "0", "applied_cursor": cur0}, "c4"),
       reply=done("c4"), **C)
    ex("stream.resume.next-connection", before=O, connection="new", use=use, send=call("stream.resume", resume), reply=begun(), **C)
    ex("stream.resume.commit", before=O + ["stream.commit"], connection="new", use=use, volatile=end(1),
       send=call("stream.resume", resume), reply=begun(), pushes=change(1, 1, [edits], cur1, v1),
       note="The commit after the cursor, with messages from 1.", **C)
    bad = lambda code, id_="c3": error("CursorInvalid:" + code, id_=id_)
    ex("stream.resume.scope", before=S, use=use, send=call("stream.resume", dict(resume, scope="tree"), "c3"),
       reply=bad("ScopeMismatch"), **C)
    ex("stream.resume.state", before=S, use=use, reply=bad("StateMismatch"),
       send=call("stream.resume", dict(resume, frontier_fingerprint="0" * 64), "c3"), **C)
    swapped = [before[1], before[0]] + before[2:]
    for id_, code, cur, note in (
            ("generation", "NewGeneration", cursor(before, v0, c0, b"\0" * 16), "A cursor of another generation."),
            ("ahead", "AheadOfHead", cur1, "The store stands at commit 4, as after a restore."),
            ("prefix", "PrefixMismatch", cursor(swapped, v0, c0), "Commit 4 again, but after other commits.")):
        ex("stream.resume." + id_, reply=bad(code, "c1"), send=call("stream.resume", dict(resume, cursor=cur)), note=note, **C)
    ex("stream.resume.evicted", "codec", send=call("stream.resume", resume), reply=bad("Evicted", "c1"))
    ex("stream.resume.damaged", reply=invalid("cursor", "Token"),
       send=call("stream.resume", dict(resume, cursor=b64(b"\1\1" + bytes(217)))), **C)
    full = lambda id_="c2": error("ResourceExhausted:Subscriptions", id_=id_)
    ex("stream.resume.limit", before=O, limits={"subscriptions": 1}, use=use, send=call("stream.resume", resume, "c2"),
       reply=full(), **C)
    unsupported = invalid("scope", "Unsupported")
    ex("stream.open.wide", send=call("stream.open", dict(open_, scope="repository")), reply=unsupported)
    ex("stream.open.docs", send=call("stream.open", dict(open_, scope={"docs": [c0.hex()]})), reply=unsupported)
    ex("stream.open.window", send=call("stream.open", dict(open_, window_bytes=W - 1)), reply=invalid("window_bytes", "Value"))
    ex("stream.open.window-cap", limits={"window_max_bytes": W + 1}, send=call("stream.open", dict(open_, window_bytes=2 * W)),
       reply=begun(1, W + 1), volatile=svol, pushes=whole, note="W10: lowered to the host's maximum.", **C)
    ex("stream.open.second", before=O, limits={"subscriptions": 1}, send=call("stream.open", open_, "c2"), reply=full(), **C)
    ex("stream.open.total", before=O, limits={"window_total_bytes": 2 * W - 1}, send=call("stream.open", open_, "c2"),
       reply=full(), note="W10: a window is not lowered to what is left of the total.", **C)
    total = {"window_total_bytes": 2 * W - 1}
    ex("stream.close.after-refused", before=O + ["stream.open.total"], limits=total,
       send=call("stream.close", {"subscription": 1}, "c3"), reply=done("c3"), **C)
    ex("stream.open.after-close", before=O + ["stream.open.total", "stream.close.after-refused"], limits=total,
       send=call("stream.open", open_, "c4"), reply=begun(2, W, "c4"), volatile=svol, pushes=snapshot(2, v0, [text], size0, cur0),
       note="The window is free again. A refused call took no number.", **C)

    # Credit: the window holds the first two pushes, and the third waits for the ack.
    lengths = [len(compact(x)) for x in whole]
    small = sum(lengths[:2])
    ex("stream.open.credit", limits={"window_min_bytes": small}, send=call("stream.open", dict(open_, window_bytes=small)),
       reply=begun(1, small), volatile=svol[:1], pushes=whole[:2],
       note="The window holds these two pushes, of %d and %d bytes, and not the end, of %d." % tuple(lengths), **C)
    ex("stream.ack.credit", before=["stream.open.credit"], limits={"window_min_bytes": small}, volatile=["pushes[0].params.cursor"],
       send=call("stream.ack", dict(ack, consumed_message="2"), "c2"), reply=done(), pushes=whole[2:],
       note="The credit lets the end go.", **C)

    ex("stream.open.queued", before=["stream.open.credit"], limits={"window_min_bytes": small},
       send=call("stream.open", open_, "c2"), reply=begun(2, W, "c2"), note="The first snapshot still owns the slot.", **C)
    queued = ["stream.open.credit", "stream.open.queued"]
    ex("stream.close.release", before=queued, limits={"window_min_bytes": small},
       send=call("stream.close", {"subscription": 1}, "c3"), reply=done("c3"), volatile=svol,
       pushes=snapshot(2, v0, [text], size0, cur0), **C)
    ex("stream.commit.queued", before=queued, limits={"window_min_bytes": small}, send=call("doc.edit", p, "c3"),
       use={"params.base": "stream.open.credit#pushes[0].params.version.heads"},
       reply=at("c3", edit_answer(p)), volatile=[REF2], note="The second open has answered. Its snapshot still waits.", **C)
    updated = {"text": {"text": "a🙂", "runs": [dict(run, len=1), {k: insert[k] for k in run}]}}
    ex("stream.close.after-commit", before=queued + ["stream.commit.queued"], limits={"window_min_bytes": small},
       send=call("stream.close", {"subscription": 1}, "c4"), reply=done("c4"), volatile=svol,
       pushes=snapshot(2, v1, [updated], 1024 + 2 * 32 + 128 + 5 + 2 * 72, cur1),
       note="W27. The second snapshot includes commit 5. No live change repeats it.", **C)
    ex("stream.close.waiting", before=queued, limits={"window_min_bytes": small},
       send=call("stream.close", {"subscription": 2}, "c3"), reply=done("c3"), note="It ends before its snapshot starts.", **C)
    ex("stream.ack.after-waiting", before=queued + ["stream.close.waiting"], limits={"window_min_bytes": small},
       volatile=["pushes[0].params.cursor"], send=call("stream.ack", dict(ack, consumed_message="2"), "c4"), reply=done("c4"),
       pushes=whole[2:], note="The running snapshot goes on where it was.", **C)
    ex("stream.ack.after-end", before=queued + ["stream.close.waiting", "stream.ack.after-waiting"],
       limits={"window_min_bytes": small}, send=call("stream.ack", dict(ack, consumed_message="3"), "c5"), reply=done("c5"),
       note="It ran once. Nothing follows.", **C)

    spent = sum(lengths)
    zero = {"window_min_bytes": spent}
    ex("stream.open.full", limits=zero, send=call("stream.open", dict(open_, window_bytes=spent)),
       reply=begun(1, spent), volatile=svol, pushes=whole, note="The snapshot fills the window.", **C)
    ex("stream.commit.paused", before=["stream.open.full"], limits=zero, send=call("doc.edit", p, "c2"),
       use={"params.base": "stream.open.full#pushes[0].params.version.heads"},
       reply=at("c2", edit_answer(p)), volatile=[REF2], note="No credit remains. The host asks for no page.", **C)
    ex("stream.ack.paused", before=["stream.open.full", "stream.commit.paused"], limits=zero,
       send=call("stream.ack", ack, "c3"), reply=done("c3"), volatile=end(1),
       pushes=change(1, 4, [edits], cur1, v1), note="The acknowledgement lets the host pull commit 5.", **C)
    part1 = size1 - 2 * 32  # the commit's charge before its end names two heads
    unread = dict(zero, snapshot_bytes=part1 - 1)
    ex("stream.open.full-low", limits=unread, send=call("stream.open", dict(open_, window_bytes=spent)),
       reply=begun(1, spent), volatile=svol, pushes=whole, **C)
    ex("stream.commit.unread", before=["stream.open.full-low"], limits=unread, send=call("doc.edit", p, "c2"),
       use={"params.base": "stream.open.full-low#pushes[0].params.version.heads"},
       reply=at("c2", edit_answer(p)), volatile=[REF2],
       note="The commit is too large. Without credit the host has not read it, so it sends no reset.", **C)
    ex("stream.ack.unread", before=["stream.open.full-low", "stream.commit.unread"], limits=unread,
       send=call("stream.ack", ack, "c3"), reply=done("c3"),
       pushes=[push("stream.reset", subscription=1, message="4", code="CursorInvalid:Evicted", detail={})], **C)

    # Resets.
    reset = lambda sub, m, code, detail=None: push("stream.reset", subscription=sub, message=str(m), code=code, detail=detail or {})
    ex("stream.reset.snapshot", limits={"snapshot_bytes": size0 - 1}, send=call("stream.open", open_), reply=begun(), **C, note="W5.",
       pushes=[reset(1, 1, "SnapshotTooLarge", {"limit": str(size0 - 1)})])
    ex("stream.reset.snapshot.exact", limits={"snapshot_bytes": size0}, send=call("stream.open", open_), reply=begun(), volatile=svol,
       pushes=whole, note="Its staged size is the limit, and not over it.", **C)
    ex("stream.reset.commit.open", limits={"snapshot_bytes": size1 - 1}, send=call("stream.open", open_), reply=begun(), volatile=svol,
       pushes=whole, **C)
    ex("stream.reset.commit", before=["stream.reset.commit.open"], limits={"snapshot_bytes": size1 - 1}, send=call("doc.edit", p, "c2"),
       reply=at("c2", edit_answer(p)), volatile=[REF2], pushes=[reset(1, 4, "CursorInvalid:Evicted")],
       note="W6: the commit's staged size is one over the limit. The edit itself is kept.", **C)
    low = {"window_min_bytes": spent + 1, "snapshot_bytes": part1 - 1}
    ex("stream.open.one-byte", limits=low, send=call("stream.open", dict(open_, window_bytes=spent + 1)),
       reply=begun(1, spent + 1), volatile=svol, pushes=whole, note="The snapshot leaves one byte of credit.", **C)
    ex("stream.reset.one-byte", before=["stream.open.one-byte"], limits=low, send=call("doc.edit", p, "c2"),
       reply=at("c2", edit_answer(p)), volatile=[REF2], pushes=[reset(1, 4, "CursorInvalid:Evicted")],
       note="One byte lets the host pull the page. The part alone is over the limit. The 126-byte reset needs no credit.", **C)
    empty = version([])
    earlier = dict(resume, scope="tree", cursor=cursor(before[:2], empty), frontier_fingerprint=empty["fingerprint"])
    ex("stream.resume.reset", limits={"snapshot_bytes": 1056}, send=call("stream.resume", earlier), reply=begun(),
       pushes=[reset(1, 1, "CursorInvalid:Evicted")], note="Commit 3 ends the subscription. Commit 4 sends nothing.", **C)
    ex("stream.reset.versions", limits={"held_heads": 1}, send=call("stream.open", open_), reply=begun(),
       pushes=[reset(1, 1, "ResourceExhausted:Versions")], note="F₀ has two heads, and the host may hold one.")

    c0n = {"id": c0.hex(), "parent": ROOT, "name": "notes.md", "kind": "doc"}
    m1n = {"id": OID["m1"].hex(), "parent": ROOT, "name": "a.md", "kind": "doc"}
    s_commits = [[OID[n]] for n in ("g1", "gH", "c0", "t0", "m1")]
    tv = version([OID["m1"]])
    tree = {"tree": sorted([c0n, m1n], key=lambda n: n["id"])}
    tcur = cursor(s_commits, tv)
    ex("stream.open.tree", send=call("stream.open", dict(open_, scope="tree")), reply=begun(), volatile=svol,
       pushes=snapshot(1, tv, [tree], 1024 + 32 + 128 + 96 * 2 + 12, tcur))
    T = ["stream.open.tree"]
    _, d = params_of("T5", KEY["K"], 5)
    op = tree_op(d, move(node=OID["m1"], parent=b"\xff" * 32, name="a.md"))
    nv = version([op])
    place = {"parent": ROOT, "name": "a.md"}
    ex("stream.commit.tree", before=T, send=call("tree.delete", d, "c2"), volatile=[REF2] + end(1),
       reply=at("c2", answer(receipt(d, [(op, True)]), [op])), pushes=change(1, 4, [{"tree": [
           {"id": OID["m1"].hex(), "kind": "doc", "before": place, "after": dict(place, parent=TRASH)}]}],
           cursor(s_commits + [[op]], nv), nv))
    _, q = params_of("T2", KEY["K"], 2)
    new = tree_op(q, move("dir", name=q["name"]))
    nv = version([new])
    home = {"parent": ROOT, "name": q["name"]}
    ex("stream.commit.created", before=T, send=call("dir.create", q, "c2"), volatile=[REF2] + end(1),
       reply=at("c2", answer(receipt(q, [(new, True)], s1.TAG_CREATED, {"node": new}), [new])),
       pushes=change(1, 4, [{"tree": [{"id": new.hex(), "kind": "dir", "after": home}]}], cursor(s_commits + [[new]], nv), nv))
    u = made("undo.intent", 27, base=[new], target_author=P, target_intent=h(q["intent"]))
    gone = own_op(u, b"\1", bytes([p5.P_UNDO]) + P + h(q["intent"]), [new], [])
    nv = version([gone])
    ex("stream.commit.uncreated", before=T + ["stream.commit.created"], send=call("undo.intent", u, "c3"), volatile=[REF2] + end(1),
       reply=at("c3", answer(receipt(u, [(gone, True)], s1.TAG_VISIBLE_CHANGED, {"dags": [(TREE_DAG, True)]}), [gone])),
       pushes=change(1, 6, [{"tree": [{"id": new.hex(), "kind": "dir", "before": home}]}],
                     cursor(s_commits + [[new], [gone]], nv), nv), note="Its creation undone, the node has no place.")

    # Commits that change nothing in the scope.
    _, a = params_of("AC2", KEY["K"], 9)
    ac2 = NEW["anchors"][0]
    ex("stream.commit.anchor", before=T, send=call("anchor.create", a, "c2"), volatile=[REF2] + end(0),
       reply=at("c2", answer(receipt(a, [(ac2, True)]), [OID["t0"]])), pushes=change(1, 4, [], cursor(s_commits + [[ac2]], tv), tv),
       note="An op of the repository's own DAG moves the cursor, and not the tree's version.")
    both = version([OID["t0"], OID["m1"]])
    scur = lambda commits, v: cursor(commits, v, c0)
    ex("stream.open.doc-and-tree", send=call("stream.open", open_), reply=begun(), volatile=svol,
       pushes=snapshot(1, both, [text], size0 + 32, scur(s_commits, both)), note="A document's version also has the tree's heads.")
    moved = version([OID["t0"], op])
    ex("stream.commit.unseen", before=["stream.open.doc-and-tree"], send=call("tree.delete", d, "c2"), volatile=[REF2] + end(0),
       reply=at("c2", answer(receipt(d, [(op, True)]), [op])), pushes=change(1, 4, [], scur(s_commits + [[op]], moved), moved),
       note="Another document went to the trash. This one's text is as before, and its version is not.")
    empty = version([])
    ex("stream.open.empty-tree", store="store_G", send=call("stream.open", dict(open_, scope="tree")), reply=begun(),
       volatile=["pushes[0].params.version.frontier_ref", "pushes[1].params.cursor"],
       pushes=snapshot(1, empty, [], 1024, cursor(before[:1], empty)), note="Nothing to send, so no part.")


def pipe():
    line = lambda id_, event, note=None: ex("pipe." + id_, "codec", pipe={"event": event}, note=note)
    line("opening", "opening")
    line("ready", "ready")
    for code in ("StoreMissing", "StoreLocked", "LocksUnsupported", "StoreCorrupt", "StoreIo", "CounterOverflow",
                 "PinMismatch", "LimitsLowered", "DerivedMissing", "DeviceKeyUnavailable", "DeviceLocked", "DeviceBusy",
                 "FolderStopping", "RepeatedCrash"):
        line(code, {"failed": {"code": code, "detail": {}}})
    line("SchemaUnsupported", {"failed": {"code": "SchemaUnsupported", "detail": {"found": 9}}})
    directory = b"/home/u/.deve/run"
    name = sha(b"deve-notebook.endpoint\0" + REPO + INSTANCE)[:16].hex().encode()
    deep = b"/home/u/" + b"d" * 63
    assert len(deep + b"/" + name) == 104
    failed = lambda reason, path, **more: line("EndpointRefused." + reason, {"failed": {"code": "EndpointRefused", "detail": dict(
        {"path": b64(path), "reason": reason}, **more)}})
    for reason in ("Missing", "NotADirectory", "Owner", "Mode", "Acl"):
        failed(reason, directory)
    failed("TooLong", deep + b"/" + name)
    failed("NameInUse", directory + b"/" + name)
    failed("Io", directory + b"/" + name, errno=13)


def main():
    sessions()
    envelope()
    strict()
    commands()
    entries()
    receipts()
    uploads()
    reads()
    streams()
    pipe()
    stores = {n: dict(s) for n, s in P5["stores"].items()}
    stores["store_0"] = {"admitted": [], "bound_author": None, "host_key": "K", "host_key_grants": []}
    stores["store_G"] = {"admitted": ["g1"], "bound_author": None, "host_key": "K", "host_key_grants": []}
    fixture = {"instance": b64(INSTANCE), "generation": b64(GENERATION), "challenge": b64(CHALLENGE),
               "snapshot_bytes": str(SNAPSHOT_BYTES), "read_deadline_ms": READ_DEADLINE_MS}
    ids = [e["id"] for e in EXAMPLES]
    assert len(ids) == len(set(ids)), sorted(i for i in ids if ids.count(i) > 1)
    doc = {"spec": "docs/work/2-p6-wire.md", "fixture": fixture, "stores": stores, "examples": EXAMPLES}
    head = {k: v for k, v in doc.items() if k != "examples"}
    text = json.dumps(head, ensure_ascii=False, indent=1)[:-2] + ',\n "examples": [\n' + ",\n".join(
        "  " + json.dumps(e, ensure_ascii=False) for e in EXAMPLES) + "\n ]\n}\n"
    if sys.argv[1:] == ["--check"]:
        with open(OUT, encoding="utf-8") as f:
            if f.read() != text:
                sys.exit("gen.py: examples.json differs")
        print("examples.json is as generated")
        return
    with open(OUT, "w", encoding="utf-8") as f:
        f.write(text)
    print("%d examples, %d bytes" % (len(EXAMPLES), len(text.encode())))


if __name__ == "__main__":
    main()
