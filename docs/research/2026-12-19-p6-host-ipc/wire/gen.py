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
BODIES = {n: h(o["body"]) for n, o in B5["ops"].items()}
BODIES["gH"] = h(P5["p5_fixture_ops"]["gH"]["body"])
LG = p5.Ledger(BODIES)
OID = LG.id
P = p5.actor("P")
INSTANCE = b"/srv/deve/store"
GENERATION = bytes([0x47]) * 16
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
           "SplicesOutOfOrder": -32602, "AliasReserved": -32602, "BuilderDefect": -32603}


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


def prefix(commits):
    """S2 §5.1's prefix fingerprint after these commits, each a list of OpIds."""
    tag = b"deve-notebook.delivery\0"
    fp = sha(tag + GENERATION)
    for n, ops in enumerate(commits, 1):
        fp = sha(tag + fp + u64(n) + u64(len(ops)) + b"".join(ops))
    return fp


def cursor(commits, v, doc=None, generation=GENERATION):
    scope = b"\0" + bytes(32) if doc is None else b"\1" + doc
    return token(1, sha(INSTANCE) + generation + REPO + bytes(16) + scope + u64(len(commits)) + prefix(commits)
                 + h(v["fingerprint"]))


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


def tree_op(params, payload):
    """A tree command's op on store_S: the tree's heads are {m1}, and gH signs."""
    body = p5.op_body(REPO, b"\1", h(params["branch"]), KEY["K"], P, OID["gH"], h(params["intent"]), [OID["m1"]],
                      [OID["gH"]], payload)
    return sha(p5.TAG_OP_ID + body)


def built(vector):
    return [h(o["op_id"]) for o in P5["commands"][vector]["built_ops"]]


# ------------------------------------------------------------------ the table
EXAMPLES = []
REF, REF2 = "result.version.frontier_ref", "result.next_base.version.frontier_ref"


def ex(id_, cls="host", **k):
    e = {"id": id_, "class": cls}
    if cls == "host":
        e["store"] = k.pop("store", "store_S")
    for name in ("note", "covers", "session", "before", "use", "limits", "method", "send", "raw", "binary", "size",
                 "reply", "pushes", "close", "volatile", "pipe", "http"):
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
    hello = {"version": 1, "client": {"name": "deve", "version": "0.1.0"}, "required_capabilities": []}
    limits = {"message_bytes": 2097152, "request_bytes": 16777216, "part_bytes": 262144, "parts": 64,
              "assemblies_bytes": "67108864", "assembly_ms": 60000, "snapshot_bytes": "67108864",
              "window_min_bytes": 2097152, "read_deadline_ms": 30000}
    answer_ = {"version": 1, "capabilities": [], "repo": REPO.hex(), "instance": b64(INSTANCE),
               "host_key": KEY["K"].hex(), "author": P.hex(), "challenge": b64(b"\x11" * 32), "limits": limits}
    vol = ["result.instance", "result.challenge", "result.limits.snapshot_bytes", "result.limits.read_deadline_ms"]
    ex("hello", session="new", send=call("hello", hello), reply=result(answer_), volatile=vol)
    ex("hello.no-author", store="store_0", session="new", send=call("hello", hello), volatile=vol,
       note="The store is empty, so the host's key has no grant.",
       reply=result({k: v for k, v in answer_.items() if k != "author"}))
    ex("hello.other-version", session="new", note="W2: the rest of a later protocol's hello is not read.",
       send=call("hello", {"version": 2, "agent": "later"}),
       reply=error("IncompatibleClient", {"reason": {"version": {"supported": [1]}}}),
       close=closed(1008, "IncompatibleClient"))
    ex("hello.capability", session="new", send=call("hello", dict(hello, required_capabilities=["stream.wide"])),
       reply=error("IncompatibleClient", {"reason": {"capability": {"index": 0}}}),
       close=closed(1008, "IncompatibleClient"))
    ex("hello.required", session="new", send=call("repo.status", {}), reply=error("HelloRequired"))
    ex("hello.required.write", session="new", note="Nothing is decoded or stored.",
       send=call("doc.create", {}), reply=error("HelloRequired"))
    ex("hello.repeated", send=call("hello", hello), reply=error("InvalidRequest", {"reason": "HelloRepeated"}))
    proof = S2["sessions"]["S1"]
    bind = {"key": proof["key"], "signature": b64(h(proof["signature"]))}
    challenge = {"challenge": b64(h(proof["challenge"]))}
    ex("session.bind", send=call("session.bind", bind), reply=result({"key": proof["key"]}), limits=challenge,
       note="S2's vector S1: D2 binds, with the host's challenge fixed.")
    ex("session.bind.host-key", "codec", send=call("session.bind", {"key": KEY["K"].hex(), "signature": b64(bytes(64))}),
       note="The signature is a placeholder. The session keeps the author of hello.",
       reply=result({"key": KEY["K"].hex(), "author": P.hex()}))
    ex("session.bind.bad-proof", send=call("session.bind", dict(bind, signature=b64(bytes(64)))), limits=challenge,
       reply=error("BadSessionProof"), close=closed(1008, "BadSessionProof"))
    ex("session.bind.twice", before=["session.bind"], send=call("session.bind", bind, "c2"), limits=challenge,
       reply=error("BindNotAllowed", {"reason": "AlreadyBound"}, "c2"))
    ex("session.bind.after-write", before=["bounds.name"], send=call("session.bind", bind, "c2"), limits=challenge,
       note="A write call closes the binding, also when its params were refused.",
       reply=error("BindNotAllowed", {"reason": "AfterWrite"}, "c2"))
    ex("session.bind.root", send=call("session.bind", {"key": KEY["R"].hex(), "signature": b64(bytes(64))}),
       reply=error("BindNotAllowed", {"reason": "RootKey"}))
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
    m, p = params_of("T1", KEY["K"], 90)
    ex("envelope.notification", raw=json.dumps({"jsonrpc": "2.0", "method": m, "params": p}),
       note="A command without an ID: no answer, nothing stored, and session.bind stays open.")
    for name, id_ in (("", '"a b"'), (".empty", '""'), (".number", "7"), (".null", "null"), (".long", '"%s"' % ("c" * 129))):
        ex("envelope.call-id" + name, raw='{"jsonrpc":"2.0","id":' + id_ + "," + st + "}",
           close=closed(1008, "InvalidCallId"))
    ex("envelope.call-id.widest", send=call("repo.status", {}, "a.B-9_:" + "c" * 121), volatile=["result.instance"],
       reply=result({"repo": REPO.hex(), "instance": b64(INSTANCE), "state": "initialized", "readable_versions": [1]},
                    "a.B-9_:" + "c" * 121))
    ex("envelope.call-id.in-flight", "codec", close=closed(1008, "DuplicateCallId"),
       note="A second call with the ID of one whose answer has not been sent.")
    ex("envelope.size", size=2097153, reply=error("MessageTooLarge", {"limit": 2097152}, None),
       close=closed(1009, "MessageTooLarge"), note="A text message of 2,097,153 bytes.")
    ex("http.subprotocol", covers=["http:400"], http={"status": 400}, note="The upgrade offers no deve.v1.")
    ex("http.full", covers=["http:503"], http={"status": 503}, limits={"connections": 1},
       note="A second connection while the first is open.")


def strict():
    """S2 §4.2's refusals and equalities, in raw text."""
    def edit(id_, covers, old, new, field, rule, count=1):
        text = json.dumps(call(*params_of("C7", KEY["D2"], 60)), ensure_ascii=False)
        assert text.count(old) >= 1, (id_, old)
        ex("strict." + id_, store="store_C7", covers=[covers], raw=text.replace(old, new, count),
           reply=invalid(field, rule))

    base = OID["t0"].hex()
    c0 = OID["c0"].hex()
    edit("duplicate", "duplicate member", '"merge": false', '"merge": false, "merge": false', "merge", "Duplicate")
    edit("duplicate-escaped", "duplicate member after unescaping", '"doc": "', '"\\u0064oc": "%s", "doc": "' % c0,
         "doc", "Duplicate")
    edit("duplicate-nested", "nested duplicate member", '"pos": 1', '"pos": 1, "pos": 1', "input.splices[0].pos",
         "Duplicate")
    edit("unknown", "unknown member", '"merge": false', '"merge": false, "force": true', "params", "Unknown")
    edit("unknown-nested", "nested unknown member", '"pos": 1', '"pos": 1, "unit": "byte"', "input.splices[0]", "Unknown")
    edit("variant", "unknown variant", '"splices"', '"patch"', "input", "Variant")
    edit("type", "wrong type", '"base": ["%s"]' % base, '"base": "%s"' % base, "base", "Type")
    edit("null", "null", '"merge": false', '"merge": null', "merge", "Null")
    edit("missing", "missing member", '"merge": false, ', "", "merge", "Missing")
    edit("hex-case", "upper-case hex", base, base.upper(), "base[0]", "Hex")
    edit("hex-short", "short hex", base, base[:-1], "base[0]", "Hex")
    edit("surrogate", "lone surrogate", "\U0001f642", "\\uD800", "input.splices[0].text", "Surrogate")
    edit("negative", "negative integer", '"pos": 1', '"pos": -1', "input.splices[0].pos", "Integer")
    edit("negative-zero", "negative zero", '"pos": 1', '"pos": -0', "input.splices[0].pos", "Integer")
    edit("fraction", "fraction", '"pos": 1', '"pos": 1.0', "input.splices[0].pos", "Integer")
    edit("exponent", "exponent", '"pos": 1', '"pos": 1e0', "input.splices[0].pos", "Integer")
    edit("range", "integer out of range", '"pos": 1', '"pos": 4294967296', "input.splices[0].pos", "Integer")
    edit("boolean", "boolean as a number", '"merge": false', '"merge": 0', "merge", "Type")
    two = sorted([c0, base])
    edit("set-order", "set out of order", '"base": ["%s"]' % base, '"base": ["%s", "%s"]' % (two[1], two[0]), "base[1]",
         "Order")
    edit("set-duplicate", "set with a duplicate", '"base": ["%s"]' % base, '"base": ["%s", "%s"]' % (base, base),
         "base[1]", "Order")
    edit("first-field", "field order", '"method_version": 1', '"method_version": 2', "method_version", "Value")
    EXAMPLES[-1]["raw"] = EXAMPLES[-1]["raw"].replace('"merge": false', '"merge": null')
    EXAMPLES[-1]["note"] = "Two faults: the first in the table's order is reported."
    text = json.dumps(call(*params_of("C7", KEY["D2"], 60)), ensure_ascii=False)
    splices = '[{"pos": 1, "len": 0, "text": "x"}, {"pos": 0, "len": 0, "text": "y"}]'
    ex("strict.splices", store="store_C7", covers=["splices out of order"],
       raw=re.sub(r"\[\{.*\}\]", lambda _: splices, text), reply=error("SplicesOutOfOrder", {"index": 1}))
    ex("strict.whole", store="store_C7", note="Until P5-7 fixes the diff's constants.",
       raw=re.sub(r'"input": \{.*\}\}\}', lambda _: '"input": {"whole": "a"}}}', text),
       reply=invalid("input.whole", "Unsupported"))

    begin = {"creating_key": KEY["K"].hex(), "request_id": rid(61), "digest": "0" * 64, "total_bytes": "1",
             "part_count": 1}
    for id_, covers, total, rule in (("u64-number", "u64 as a number", 9007199254740993, "Type"),
                                     ("u64-zero", "u64 leading zero", "01", "Integer"),
                                     ("u64-range", "u64 out of range", "18446744073709551616", "Integer")):
        ex("strict." + id_, covers=[covers], send=call("write.begin", dict(begin, total_bytes=total)),
           reply=invalid("total_bytes", rule))
    submit = {"creating_key": KEY["K"].hex(), "request_id": rid(62), "digest": "0" * 64, "repo": REPO.hex()}
    for id_, covers, text in (("base64-alphabet", "base64 alphabet", "Zm-_"), ("base64-padding", "base64 padding", "Zg"),
                              ("base64-pad-bits", "base64 pad bits", "Zh=="),
                              ("base64-whitespace", "base64 whitespace", "Zm9v\n")):
        ex("strict." + id_, covers=[covers], send=call("entry.submit", dict(submit, frames=[text])),
           reply=invalid("frames[0]", "Base64"))
    ex("strict.no-frames", send=call("entry.submit", dict(submit, frames=[])), reply=invalid("frames", "Length"))
    ex("strict.signature", covers=["signature length"],
       send=call("session.bind", {"key": KEY["D2"].hex(), "signature": b64(bytes(63))}),
       reply=invalid("signature", "Base64"))

    # P5-0's own bounds, from its vectors' shapes.
    _, rename = params_of("T3", KEY["K"], 63)
    ex("bounds.reserved-node", note="P5-0: the node is reported, not the name.",
       send=call("tree.rename", dict(rename, node=ROOT, name="a/b")), reply=invalid("node", "ReservedNode"))
    ex("bounds.name", send=call("tree.rename", dict(rename, name="..")), reply=invalid("name", "InvalidName"))
    _, anchor = params_of("AC1", KEY["K"], 64)
    ex("bounds.message", send=call("anchor.create", dict(anchor, message="m" * 16385)),
       reply=invalid("message", "MessageTooLong"))
    _, alias = params_of("AL1", KEY["K"], 65)
    ex("bounds.alias", send=call("branch.alias.put", dict(alias, name="main")), reply=error("AliasReserved"))

    # Equal spellings, one digest.
    params = params_of("C7", KEY["D2"], 1)[1]
    good = edit_answer(params)
    vol = [REF2]
    text = json.dumps(call("doc.edit", params))
    assert "\\ud83d\\ude42" in text
    ex("equal.surrogate-pair", store="store_C7", covers=["surrogate pair"], raw=text, reply=good, volatile=vol)
    back = dict(reversed(list(params.items())))
    text = json.dumps({"params": back, "method": "doc.edit", "id": "c1", "jsonrpc": "2.0"}, ensure_ascii=False, indent=1)
    ex("equal.order", store="store_C7", covers=["member order and whitespace"], raw=text, reply=good, volatile=vol)
    text = json.dumps(call("doc.edit", params), ensure_ascii=False).replace('"doc.edit"', '"doc\\u002eedit"')
    ex("equal.escapes", store="store_C7", covers=["equivalent escapes"], raw=text.replace('"merge"', '"m\\u0065rge"'),
       reply=good, volatile=vol)
    d4 = P5["negative"]["D4"]
    _, t1 = params_of("T1", KEY["K"], 66)
    name = h(d4["request"])
    name = name[-(len(name) - len(h(P5["commands"]["T1"]["request"])) + 6):].decode()
    made = dict(t1, name=name, digest=d4["digest"])
    op = tree_op(made, move("doc", name=name))
    ex("equal.no-normalization", covers=["no normalization"], send=call("doc.create", made), volatile=[REF2],
       note="T1's name with e and U+0301: kept as given, so another digest than T1's.",
       reply=answer(receipt(made, [(op, True)], s1.TAG_CREATED, {"node": op}), [op]))


def edit_answer(params):
    ops = built("C7")
    return answer(receipt(params, [(o, True) for o in ops]), ops)


def commands():
    k = KEY["K"]

    def committed(id_, vector, n, op, base, tag=0, detail=None, note=None):
        m, p = params_of(vector, k, n)
        op = op(p) if callable(op) else op
        ops = [(o, True) for o in (op if isinstance(op, list) else [op])]
        ex(id_, send=call(m, p), volatile=[REF2], note=note,
           reply=answer(receipt(p, ops, tag, detail(op) if detail else None),
                        base if base is not None else [o for o, _ in ops]))
        return p, ops

    def refused(id_, vector, n, code, tag=0, detail=None, note=None):
        m, p = params_of(vector, k, n)
        ex(id_, send=call(m, p), note=note, reply=answer(receipt(p, tag=tag, detail=detail, code=code)))

    node = lambda op: {"node": op}
    committed("doc.create", "T1", 1, lambda p: tree_op(p, move("doc", name=p["name"])), None, s1.TAG_CREATED, node)
    committed("dir.create", "T2", 2, lambda p: tree_op(p, move("dir", name=p["name"])), None, s1.TAG_CREATED, node)
    committed("tree.rename", "T3", 3, lambda p: tree_op(p, move(node=OID["c0"], name=p["name"])), None)
    at = lambda n, name: {"node": OID[n], "B": (bytes(32), name), "C": (bytes(32), name)}
    refused("tree.move", "T4", 4, "NotADirectoryTarget:dst", s1.TAG_TREE, {"nodes": [at("c0", "notes.md")]})
    committed("tree.delete", "T5", 5, lambda p: tree_op(p, move(node=OID["m1"], parent=b"\xff" * 32, name="a.md")), None)
    refused("tree.restore", "T7", 6, "NotTrashedInBase", s1.TAG_TREE, {"nodes": [at("m1", "a.md")]})
    _, rename = params_of("T3", k, 7)
    rename = dict(rename, name="notes.md")
    rename["digest"] = p5.digest(p5.command(REPO, "tree.rename", P, p5.encode_args("tree.rename", {
        "node": OID["c0"], "B": p5.Bv(MAIN_B, [OID["m1"]], h(rename["intent"])), "name": "notes.md"}))).hex()
    ex("tree.rename.achieved", send=call("tree.rename", rename), volatile=[REF2], note="Already achieved, with no op.",
       reply=answer(receipt(rename, [], s1.TAG_ALREADY), [OID["m1"]]))

    params = params_of("C7", KEY["D2"], 1)[1]
    ex("doc.edit", store="store_C7", send=call("doc.edit", params), reply=edit_answer(params), volatile=[REF2])
    ex("doc.edit.resend", store="store_C7", before=["doc.edit"], send=call("doc.edit", params, "c2"), volatile=[REF2],
       note="The same receipt, flags included, and the next base again.",
       reply=dict(edit_answer(params), id="c2"))
    other = dict(params, merge=True)
    other["digest"] = p5.digest(p5.command(REPO, "doc.edit", P, p5.encode_args("doc.edit", {
        "doc": OID["c0"], "B": p5.Bv(MAIN_B, [OID["t0"]], h(params["intent"])), "merge": True,
        "input": ("splices", [(1, 1, "\U0001f642")])}))).hex()
    ex("doc.edit.conflict", store="store_C7", before=["doc.edit"], send=call("doc.edit", other, "c2"),
       reply=error("RequestConflict", id_="c2"), note="The same request ID with other content.")

    ac1 = P5["commands"]["AC1"]["built_ops"][0]["op_id"]
    committed("anchor.create", "AC1", 8, h(ac1), [], note="An empty version. The next base is the command's own base.")
    ac2 = h(P5["commands"]["AC2"]["built_ops"][0]["op_id"])
    committed("anchor.create.at-t0", "AC2", 9, ac2, [OID["t0"]])
    committed("undo.intent", "UN1", 10, built("UN1"), None, s1.TAG_VISIBLE_CHANGED,
              lambda _: {"dags": [(b"\2" + OID["c0"], True)]})
    refused("redo.ops", "RD1", 11, "InvalidRevert")
    _, p = params_of("AL1", k, 12)
    ex("branch.alias.put", send=call("branch.alias.put", p), reply=answer(receipt(p)), note="No op and no next base.")
    refused("branch.alias.put.changed", "AL2", 13, "AliasChanged")
    refused("branch.alias.remove", "AL3", 14, "AliasChanged")

    # S2 §1.5's rows before the trial.
    m, p = params_of("T1", k, 20)
    ex("row.creating-key", send=call(m, dict(p, creating_key=KEY["D2"].hex())),
       reply=error("CreatingKeyMismatch", {"session_key": k.hex()}))
    ex("row.digest", send=call(m, dict(p, digest="0" * 64)), reply=error("DigestMismatch", {"computed": p["digest"]}))
    r2 = h(B5["repos"]["R2"])
    foreign = p5.digest(p5.command(r2, m, P, p5.encode_args(m, {
        "parent": bytes(32), "B": p5.Bv(MAIN_B, [OID["m1"]], h(p["intent"])), "name": p["name"]})))
    ex("row.repository", send=call(m, dict(p, repo=r2.hex(), digest=foreign.hex())),
       reply=error("RepositoryMismatch", {"repo": REPO.hex()}))
    ex("row.not-initialized", store="store_0", send=call(m, p), reply=error("NotInitialized"))
    _, q = params_of("NB1", KEY["D1"], 21)
    ex("row.author", store="store_S0", send=call(m, q), reply=error("AuthorNotBound"))
    ex("row.host-session", before=["session.bind"], limits={"challenge": b64(b"\x11" * 32)},
       send=call(m, dict(p, creating_key=KEY["D2"].hex()), "c2"), reply=error("CommandNeedsHostSession", id_="c2"))
    for code in ("ClockUnavailable", "SignRefused", "DeviceKeyUnavailable", "BuilderDefect"):
        ex("row." + code, "codec", send=call(m, p), reply=error(code))
    for code in ("StoreCorrupt", "StoreIo", "CounterOverflow"):
        ex("fatal." + code, "codec", send=call(m, p), reply=error(code, {"outcome": "unknown"}), close=closed(1011, code))
    ex("fatal.read", "codec", send=call("repo.status", {}), reply=error("StoreCorrupt"), close=closed(1011, "StoreCorrupt"))
    ex("fatal.queued", "codec", send=call(m, p), reply=error("StoreStopped", {"cause": "StoreCorrupt"}),
       note="The Close that follows carries the cause.")
    ex("clean-stop", "codec", close=closed(1001, ""), note="After a signal, or the idle exit.")
    ex("next-base.unavailable", "codec", send=call("undo.intent", params_of("UN1", k, 22)[1]),
       note="O5: the set is too wide to hold. The receipt still comes.",
       reply=result({"outcome": {"receipt": receipt(params_of("UN1", k, 22)[1], [(o, True) for o in built("UN1")],
                                                    s1.TAG_VISIBLE_CHANGED, {"dags": [(b"\2" + OID["c0"], True)]})},
                     "next_base": {"unavailable": {"count": 600000}}}))


MAIN_B = bytes(16)


def submit(frames, n, key="K"):
    d = p5.digest(p5.signed_entry(REPO, frames)).hex()
    return {"creating_key": KEY[key].hex(), "request_id": rid(n), "digest": d, "repo": REPO.hex(),
            "frames": [b64(f) for f in frames]}


def entries():
    p = submit([frame("g1")], 30)
    ex("entry.submit", store="store_0", send=call("entry.submit", p), note="The first grant, on an empty store.",
       reply=answer(receipt(p, [(OID["g1"], True)], form=2)))
    ex("entry.submit.genesis-twice", send=call("entry.submit", p), reply=error("InitLedgerNotEmpty"))
    w = submit([frame("m1")], 31)
    judgment = sha(b"example judgment")[:16].hex()
    ex("entry.submit.waiting", store="store_G", send=call("entry.submit", w), volatile=["result.outcome.waiting.judgment"],
       note="m1's parent c0 is missing.",
       reply=result({"outcome": {"waiting": {"count": 1, "judgment": judgment}}}))
    q = {"request_id": w["request_id"], "digest": w["digest"]}
    use = {"params.judgment": "entry.submit.waiting#reply.result.outcome.waiting.judgment"}
    m = dict(q, judgment=judgment, page=0)
    W = ["entry.submit.waiting"]
    ex("request.missing", store="store_G", before=W, use=use, send=call("request.missing", m, "c2"),
       reply=result({"missing": [OID["c0"].hex()]}, "c2"))
    ex("request.missing.past-the-end", store="store_G", before=W, use=use, send=call("request.missing", dict(m, page=1), "c2"),
       reply=invalid("page", "NoSuchPage", "c2"))
    ex("request.missing.other-request", store="store_G", before=W, use=use,
       send=call("request.missing", dict(m, request_id=rid(99)), "c2"), reply=invalid("judgment", "Mismatch", "c2"))
    ex("request.missing.expired", send=call("request.missing", m), reply=error("PageCursorInvalid:WaitingExpired"))
    ex("request.status.waiting", store="store_G", before=W, send=call("request.status", q, "c2"),
       reply=result({"outcome": "waiting"}, "c2"))
    bad = frame("t0")[:-64] + bytes(64)
    b = submit([bad], 32)
    r = receipt(b, code="BadSignature", failing=(0, OID["t0"]), form=2)
    ex("entry.submit.rejected", send=call("entry.submit", b), reply=answer(r))
    ex("request.status.entry", before=["entry.submit.rejected"], covers=["entry"], reply=result({"outcome": {"receipt": r}}, "c2"),
       send=call("request.status", {"request_id": b["request_id"], "digest": b["digest"]}, "c2"))
    short = submit([b"\0\0"], 33)
    ex("entry.submit.unframed", send=call("entry.submit", short), note="A frame that fails stage 1 has no OpId.",
       reply=answer(receipt(short, code="Malformed{framing}", failing=(0, None), form=2)))

    p = params_of("C7", KEY["D2"], 1)[1]
    q = {"request_id": p["request_id"], "digest": p["digest"]}
    r = receipt(p, [(o, True) for o in built("C7")])
    ex("request.status", store="store_C7", before=["doc.edit"], send=call("request.status", q, "c2"),
       reply=result({"outcome": {"receipt": r}}, "c2"))
    ex("request.status.unknown", store="store_C7", send=call("request.status", q), reply=result({"outcome": "unknown"}))
    ex("request.status.conflict", store="store_C7", before=["doc.edit"],
       send=call("request.status", dict(q, digest="0" * 64), "c2"), reply=result({"outcome": "request_conflict"}, "c2"))
    d = dict(q, fingerprint=r["fingerprint"], section=1, page=0)
    ex("request.detail.inline", store="store_C7", before=["doc.edit"], send=call("request.detail", d, "c2"),
       note="The receipt carries this page already.", reply=invalid("page", "NoSuchPage", "c2"))
    ex("request.detail.conflict", store="store_C7", before=["doc.edit"],
       send=call("request.detail", dict(d, digest="0" * 64), "c2"), reply=error("RequestConflict", id_="c2"))
    ex("request.detail.changed", store="store_C7", before=["doc.edit"],
       send=call("request.detail", dict(d, fingerprint="0" * 64), "c2"),
       reply=error("PageCursorInvalid:ReceiptChanged", id_="c2"))
    ex("request.detail.no-record", store="store_C7", send=call("request.detail", d), note="W4.",
       reply=error("PageCursorInvalid:ReceiptChanged"))
    ex("request.detail.section", store="store_C7", send=call("request.detail", dict(d, section=3)),
       reply=invalid("section", "Value"))
    many = submit([frame("g7")] * 1025, 34)
    del many["frames"]
    ops = [(OID["g7"], i == 0) for i in range(1025)]
    r = receipt(many, ops, form=2)
    ex("request.detail", "codec", note="The last op of an entry of 1,025 copies of g7.",
       send=call("request.detail", {"request_id": many["request_id"], "digest": many["digest"],
                                    "fingerprint": r["fingerprint"], "section": 1, "page": 1}),
       reply=result({"content": {"ops": [{"op": OID["g7"].hex(), "new": False}]}}))
    why = {"reason": 1, "candidates": [{"grant": OID["gH"], "expires_at": None,
                                        "revocations": sorted(sha(b"revocation %d" % i) for i in range(2100))}]}
    r = receipt(p, tag=s1.TAG_SIGNING, detail=why, code="SigningRefused:Revoked")
    ex("receipt.wide-detail", "codec", method="request.status", reply=result({"outcome": {"receipt": r}}),
       note="A detail over 65,536 bytes is not inline: the grant has 2,100 revocations.")
    ex("request.detail.detail", "codec", note="The last page of that detail.",
       send=call("request.detail", dict(d, fingerprint=r["fingerprint"], section=2, page=1)),
       reply=result({"content": {"detail": b64(s1.DETAIL_ENCODERS[s1.TAG_SIGNING](why)[65536:])}}))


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
        e = ex("receipt.s1." + r["name"], "codec", method="request.status", reply=result({"outcome": {"receipt": out}}),
               note="S1's record vector of this name.")
        if i["form"] == 2:
            e["covers"] = ["entry"]
    with open(os.path.join(RESEARCH, "..", "..", "crates", "deve-model", "src", "code.rs"), encoding="utf-8") as f:
        rust = f.read()
    tag = None
    for line in rust[rust.index("codes! {"):rust.index("unrecorded {", rust.index("codes! {"))].split("\n"):
        m = re.match(r"\s*(0x\w{4}) => \{", line)
        tag = int(m.group(1), 16) if m else tag
        m = re.match(r'\s*\w+ => "([^"]+)"', line)
        if not m or m.group(1) in known:
            continue
        code = m.group(1)
        detail, failing = None, None
        if tag == 0x0011:
            detail = {"dag": b"\2" + OID["c0"], "exact_parent_count": 32763, "required_bytes": 1048590, "limit": 1048576}
        elif tag == 0x0012:
            place = (bytes(32), "a.md")
            detail = {"nodes": [{"node": OID["m1"], "B": place, "C": place}]}
        elif tag == 0x0013:
            reason = ["Revoked", "LeaseExpired", "NoGrant"].index(code.split(":")[1]) + 1
            cands = [{"grant": OID["gH"], "expires_at": 1800000000 if reason == 2 else None,
                      "revocations": [OID["r1"]] if reason == 1 else []}]
            detail = {"reason": reason, "candidates": cands if reason < 3 else []}
        elif tag == 0 and code not in ("DependsOnRejectedRequest", "UnknownBase", "AliasChanged", "InvalidRevert",
                                       "EmptyUndo"):
            failing = (0, OID["t0"])
        assert tag != 0x0010, code
        p = {"creating_key": KEY["K"].hex(), "request_id": rid(1000), "digest": sha(code.encode()).hex(), "repo": REPO.hex()}
        ex("receipt." + code, "codec", method="request.status",
           reply=result({"outcome": {"receipt": receipt(p, tag=tag, detail=detail, code=code, failing=failing, form=1)}}))


def uploads():
    m, p = params_of("C7", KEY["D2"], 40)
    raw = h(P5["commands"]["C7"]["request"])
    who = {"creating_key": p["creating_key"], "request_id": p["request_id"], "digest": p["digest"]}
    C = {"store": "store_C7"}
    begin = dict(who, total_bytes=str(len(raw)), part_count=1)
    ex("write.begin", send=call("write.begin", begin), reply=result({"upload_id": 1, "received": 0}), **C)
    part = dict({"upload_id": 1}, **who, index=0, data=b64(raw))
    ex("write.part", before=["write.begin"], send=call("write.part", part, "c2"), reply=result({"received": 1}, "c2"), **C)
    done = dict({"upload_id": 1}, **who)
    B, Q = ["write.begin"], ["write.begin", "write.part"]
    ex("write.finish", before=Q, send=call("write.finish", done, "c3"), reply=dict(edit_answer(p), id="c3"),
       volatile=[REF2], note="The answer of the same command in one message.", **C)
    ex("write.finish.again", before=Q + ["write.finish"], send=call("write.finish", done, "c4"),
       reply=error("UnknownUpload", id_="c4"), note="The assembly is gone. request.status tells the outcome.", **C)
    ex("write.begin.again", before=Q, send=call("write.begin", begin, "c3"), note="The same description: its progress.",
       reply=result({"upload_id": 1, "received": 1}, "c3"), **C)
    ex("write.part.repeat", before=Q, send=call("write.part", part, "c3"), reply=result({"received": 1}, "c3"), **C)
    ex("write.abort", before=B, send=call("write.abort", done, "c2"), reply=result({}, "c2"), **C)
    ex("write.abort.again", before=B + ["write.abort"], send=call("write.abort", done, "c3"),
       reply=error("UnknownUpload", id_="c3"), **C)
    for id_, change, code in (("gap", {"index": 1}, "Gap"), ("identity", {"digest": "0" * 64}, "IdentityChanged"),
                              ("too-large", {"data": ""}, "PartTooLarge"),
                              ("base64", {"data": "Zh=="}, "InvalidBase64")):
        e = ex("write.part." + id_, before=B, send=call("write.part", dict(part, **change), "c2"),
               reply=error("AssemblyBroken:" + code, id_="c2"), **C)
        if id_ == "too-large":
            e.update(fill={"params.data": 262145}, note="One byte over 256 KiB.")
    ex("write.part.changed", before=Q, send=call("write.part", dict(part, data=b64(raw[:-1] + b"\0")), "c3"),
       reply=error("AssemblyBroken:PartChanged", id_="c3"), **C)
    ex("write.part.after-broken", before=B + ["write.part.gap"], send=call("write.part", part, "c3"),
       reply=error("UnknownUpload", id_="c3"), note="The assembly went with the error.", **C)
    ex("write.finish.incomplete", before=B, send=call("write.finish", done, "c2"),
       reply=error("AssemblyBroken:Incomplete", id_="c2"), **C)
    ex("write.begin.too-large", send=call("write.begin", dict(begin, total_bytes="16777217", part_count=65)),
       reply=error("RequestTooLarge", {"limit": 16777216}), **C)
    ex("write.begin.parts", send=call("write.begin", dict(begin, part_count=2)), reply=invalid("part_count", "Value"), **C)
    ex("write.begin.key", send=call("write.begin", dict(begin, creating_key=KEY["K"].hex())),
       reply=error("CreatingKeyMismatch", {"session_key": KEY["D2"].hex()}), **C)
    ex("write.begin.second", before=B, send=call("write.begin", dict(begin, request_id=rid(41)), "c2"), note="W7.",
       reply=error("AssemblyLimit", {"limit": "Connection"}, "c2"), **C)
    ex("write.begin.budget", "codec", send=call("write.begin", begin), reply=error("AssemblyLimit", {"limit": "Host"}))

    def finish(id_, vector, reply_, key="K", store="store_S", n=42):
        """A request whose bytes decode to nothing, or to a command out of bounds."""
        raw = h(P5["negative"][vector]["request"])
        d = p5.digest(raw).hex()
        w = {"creating_key": KEY[key].hex(), "request_id": rid(n), "digest": d}
        ex(id_ + ".begin", store=store, send=call("write.begin", dict(w, total_bytes=str(len(raw)), part_count=1)),
           reply=result({"upload_id": 1, "received": 0}))
        ex(id_ + ".part", store=store, before=[id_ + ".begin"],
           send=call("write.part", dict({"upload_id": 1}, **w, index=0, data=b64(raw)), "c2"),
           reply=result({"received": 1}, "c2"))
        ex(id_, store=store, before=[id_ + ".begin", id_ + ".part"], note="P5's negative vector %s." % vector,
           send=call("write.finish", dict({"upload_id": 1}, **w), "c3"), reply=reply_)

    finish("bytes.option", "N1", invalid("request.expected", "Variant", "c3"))
    finish("bytes.trailing", "N2", invalid("request", "Trailing", "c3"))
    finish("bytes.length", "N3", invalid("request", "Length", "c3"))
    finish("bytes.order", "N4", invalid("request", "Order", "c3"))
    finish("bytes.method-version", "N6", invalid("request.method_version", "Value", "c3"))
    finish("bytes.utf8", "N7", invalid("request", "Utf8", "c3"), key="D2", store="store_C7")
    finish("bytes.bound", "X1", invalid("request.node", "ReservedNode", "c3"))

    content = u32(1) + OID["t0"]
    f = {"digest": sha(content).hex(), "total_bytes": str(len(content)), "part_count": 1}
    ex("frontier.begin", send=call("frontier.begin", f), reply=result({"upload_id": 1, "received": 0}))
    fp = {"upload_id": 1, "index": 0, "data": b64(content)}
    ex("frontier.part", before=["frontier.begin"], send=call("frontier.part", fp, "c2"), reply=result({"received": 1}, "c2"))
    F = ["frontier.begin", "frontier.part"]
    v = version([OID["t0"]])
    ex("frontier.finish", before=F, send=call("frontier.finish", {"upload_id": 1}, "c3"), reply=result({"version": v}, "c3"),
       volatile=[REF])
    ex("frontier.abort", before=F[:1], send=call("frontier.abort", {"upload_id": 1}, "c2"), reply=result({}, "c2"))
    ex("frontier.begin.length", send=call("frontier.begin", dict(f, total_bytes="35")), reply=invalid("total_bytes", "Value"))
    ex("frontier.begin.too-wide", reply=error("FrontierTooWide", {"limit": 524287}),
       send=call("frontier.begin", dict(f, total_bytes=str(4 + 32 * 524288), part_count=65)))
    for id_, data, reply_ in (("digest", u32(1) + OID["c0"], None), ("count", u32(2) + OID["t0"], invalid("heads", "Mismatch", "c3"))):
        g = dict(f) if id_ == "digest" else dict(f, digest=sha(data).hex())
        ex("frontier.%s.begin" % id_, send=call("frontier.begin", g), reply=result({"upload_id": 1, "received": 0}))
        ex("frontier.%s.part" % id_, before=["frontier.%s.begin" % id_], reply=result({"received": 1}, "c2"),
           send=call("frontier.part", dict(fp, data=b64(data)), "c2"))
        ex("frontier.finish.%s" % id_, before=["frontier.%s.begin" % id_, "frontier.%s.part" % id_],
           send=call("frontier.finish", {"upload_id": 1}, "c3"),
           reply=reply_ or error("DigestMismatch", {"computed": sha(data).hex()}, "c3"))
    many = wide(1025, b"head")
    use = {"params.frontier_ref": "frontier.finish#reply.result.version.frontier_ref"}
    ex("frontier.heads", before=F + ["frontier.finish"], use=use, reply=result({"heads": [OID["t0"].hex()]}, "c4"),
       send=call("frontier.heads", {"frontier_ref": v["frontier_ref"], "page": 0}, "c4"))
    ex("frontier.heads.expired", send=call("frontier.heads", {"frontier_ref": many["frontier_ref"], "page": 0}),
       reply=error("FrontierRefExpired"))


def reads():
    tree = version([OID["m1"]])
    doc = version([OID["t0"], OID["m1"]])
    c0, m1 = OID["c0"].hex(), OID["m1"].hex()
    node = lambda n, name: {"id": OID[n].hex(), "parent": ROOT, "name": name, "kind": "doc"}
    a, n_ = node("m1", "a.md"), node("c0", "notes.md")
    ls = {"branch": MAIN, "at": "tip", "parent": ROOT}
    ex("tree.list", send=call("tree.list", ls), reply=result({"version": tree, "nodes": [a, n_]}), volatile=[REF],
       note="By name bytes: a.md, then notes.md.")
    tok = page("tree.list", ls, tree["fingerprint"], bytes([8]) + b"notes.md" + OID["c0"])
    one = {"page_rows": 1}
    ex("tree.list.page-1", limits=one, send=call("tree.list", ls), volatile=[REF],
       reply=result({"version": tree, "nodes": [a], "next": tok}))
    use = {"params.at.frontier_ref": "tree.list.page-1#reply.result.version.frontier_ref"}
    ex("tree.list.page-2", limits=one, before=["tree.list.page-1"], use=use, volatile=[REF],
       send=call("tree.list", dict(ls, at={"frontier_ref": tree["frontier_ref"]}, page=tok), "c2"),
       reply=result({"version": tree, "nodes": [n_]}, "c2"))
    ex("tree.list.page-2.by-heads", limits=one, volatile=[REF], note="The token needs no ref, only the version.",
       send=call("tree.list", dict(ls, at={"frontier": [m1]}, page=tok)), reply=result({"version": tree, "nodes": [n_]}))
    ex("page.at-tip", send=call("tree.list", dict(ls, page=tok)), reply=invalid("at", "Value"))
    heads = {"frontier": [m1]}
    raw = bytearray(base64.b64decode(tok))
    raw[40] ^= 1
    ex("page.damaged", send=call("tree.list", dict(ls, at=heads, page=b64(bytes(raw)))), reply=invalid("page", "Token"))
    ex("page.other-query", send=call("tree.list", dict(ls, at=heads, parent=TRASH, page=tok)), reply=invalid("page", "Token"))
    gone = version([sha(b"a head the store lost")])
    ex("page.frontier-unknown", reply=error("PageCursorInvalid:FrontierUnknown"),
       send=call("tree.list", dict(ls, at={"frontier": gone["heads"]},
                                   page=page("tree.list", ls, gone["fingerprint"], bytes([4]) + b"a.md" + OID["m1"]))))
    ex("at.unknown-base", send=call("tree.list", dict(ls, at={"frontier": gone["heads"]})), reply=error("UnknownBase"))
    ex("at.expired", send=call("tree.list", dict(ls, at={"frontier_ref": "0" * 32})), reply=error("FrontierRefExpired"))
    ex("at.unknown-anchor", send=call("tree.list", dict(ls, at={"anchor": c0})), reply=error("UnknownAnchor"))
    ac2 = h(P5["commands"]["AC2"]["built_ops"][0]["op_id"])
    ex("at.other-branch", before=["anchor.create.at-t0"], reply=error("AnchorBranchMismatch", {"branch": MAIN}, "c2"),
       send=call("tree.list", dict(ls, branch="42" * 16, at={"anchor": ac2.hex()}), "c2"))
    ex("at.too-wide", "codec", send=call("tree.list", ls), reply=error("ResourceExhausted:Versions"))

    r = {"branch": MAIN, "at": "tip", "root": "root", "components": ["a.md"]}
    ex("tree.resolve", send=call("tree.resolve", r), volatile=[REF], reply=result({"version": tree, "id": m1, "kind": "doc"}))
    ex("tree.resolve.root", send=call("tree.resolve", dict(r, components=[])), volatile=[REF],
       reply=result({"version": tree, "id": ROOT, "kind": "dir"}))
    vol = ["error.data.detail.version.frontier_ref"]
    ex("tree.resolve.not-found", send=call("tree.resolve", dict(r, components=["b.md"])), volatile=vol,
       reply=error("PathNotFound", {"version": tree, "parent": ROOT, "component": 0}))
    ex("tree.resolve.not-a-directory", send=call("tree.resolve", dict(r, components=["a.md", "x"])), volatile=vol,
       reply=error("PathNotADirectory", {"version": tree, "parent": m1, "component": 1}))
    ex("tree.resolve.invalid", send=call("tree.resolve", dict(r, components=["a.md", ".."])),
       reply=error("InvalidPath", {"component": 1}))
    amb = {"branch": MAIN, "version": tree, "parent": ROOT, "component": 0, "name": "a.md"}
    both = sorted([{"id": m1, "kind": "doc"}, {"id": OID["m2"].hex(), "kind": "dir"}], key=lambda c: c["id"])
    ex("tree.resolve.ambiguous", "codec", send=call("tree.resolve", r), reply=error("AmbiguousPath", dict(amb, candidates=both)))
    tok2 = page("tree.resolve", r, tree["fingerprint"], u32(0) + h(both[1]["id"]))
    ex("tree.resolve.ambiguous.page-1", "codec", send=call("tree.resolve", r),
       reply=error("AmbiguousPath", dict(amb, candidates=both[:1], next=tok2)))
    ex("tree.resolve.ambiguous.page-2", "codec",
       send=call("tree.resolve", dict(r, at={"frontier_ref": tree["frontier_ref"]}, page=tok2)),
       reply=error("AmbiguousPath", dict(amb, candidates=both[1:])))

    v = {"branch": MAIN, "at": "tip", "scope": {"doc": c0}}
    run = lambda off, n: {"op": OID["t0"].hex(), "offset": off, "len": n, "author": P.hex()}
    part = {"doc": {"doc": c0, "text": "ab", "runs": [run(0, 2)]}}
    nodes = sorted([a, n_], key=lambda x: x["id"])
    ex("view.get.doc", send=call("view.get", v), volatile=[REF], reply=result({"version": doc, "parts": [part]}))
    ex("view.get.tree", send=call("view.get", dict(v, scope="tree")), volatile=[REF],
       reply=result({"version": tree, "parts": [{"tree": nodes}]}))
    empty = {"doc": {"doc": m1, "text": "", "runs": []}}
    two = [x for _, x in sorted([(c0, part), (m1, empty)], key=lambda x: x[0])]
    ex("view.get.docs", send=call("view.get", dict(v, scope={"docs": sorted([c0, m1])})), volatile=[REF],
       reply=result({"version": doc, "parts": two}), note="An empty document still has its part.")
    ex("view.get.repository", send=call("view.get", dict(v, scope="repository")), volatile=[REF],
       reply=result({"version": doc, "parts": [{"tree": nodes}] + two}))
    ex("view.get.no-docs", send=call("view.get", dict(v, scope={"docs": []})), reply=invalid("scope.docs", "Length"))
    ex("view.get.unknown-doc", send=call("view.get", dict(v, scope={"doc": OID["g1"].hex()})), volatile=[REF],
       note="A document that the version does not hold reads as empty.",
       reply=result({"version": tree, "parts": [{"doc": {"doc": OID["g1"].hex(), "text": "", "runs": []}}]}))
    tok3 = page("view.get", v, doc["fingerprint"], b"\1" + OID["c0"] + u32(1))
    ex("view.get.page-1", "codec", send=call("view.get", v), note="A page cut inside a run.",
       reply=result({"version": doc, "parts": [{"doc": {"doc": c0, "text": "a", "runs": [run(0, 1)]}}], "next": tok3}))
    ex("view.get.page-2", "codec", send=call("view.get", dict(v, at={"frontier": doc["heads"]}, page=tok3)),
       reply=result({"version": doc, "parts": [{"doc": {"doc": c0, "text": "b", "runs": [run(1, 1)]}}]}))
    out = {"doc": {"doc": c0, "text": "ab"}}
    ex("view.checkout", send=call("view.checkout", v), volatile=[REF], reply=result({"version": doc, "parts": [out]}))
    ex("view.checkout.tree", send=call("view.checkout", dict(v, scope="tree")), volatile=[REF],
       reply=result({"version": tree, "parts": [{"tree": nodes}]}))
    ex("view.checkout.page-1", "codec", send=call("view.checkout", v),
       reply=result({"version": doc, "parts": [{"doc": {"doc": c0, "text": "a"}}],
                     "next": page("view.checkout", v, doc["fingerprint"], b"\1" + OID["c0"] + u32(1))}))

    hist = {"branch": MAIN, "at": "tip", "doc": c0}
    op = LG.op["t0"]
    row = {"op_id": OID["t0"].hex(), "branch": MAIN, "author": op["author"].hex(), "signer": op["signer"].hex(),
           "grant": op["grant"].hex(), "intent": op["intent"].hex(), "parents": [x.hex() for x in op["parents"]],
           "auth_deps": [x.hex() for x in op["auth_deps"]], "payload": {"insert": {"pos": 0, "text": "ab"}}, "more": False}
    timed = lambda x: {k: v for kv in x.items() for k, v in ([kv, ("received_ms_local", "1796428800001")]
                                                             if kv[0] == "intent" else [kv])}
    ex("history.list", send=call("history.list", hist), reply=result({"version": doc, "rows": [row]}),
       limits={"clock": None}, volatile=[REF], note="The store's host has no clock.")
    ex("history.list.filter", send=call("history.list", dict(hist, filter={"author": p5.actor("E").hex()})), volatile=[REF],
       reply=result({"version": doc, "rows": []}))
    f1 = dict(timed(row), payload={"insert": {"pos": 0, "text": "a"}}, more=True)
    f2 = dict(timed(row), parents=[], auth_deps=[], payload={"insert": {"pos": 0, "text": "b"}})
    q = dict(hist, filter={})
    tok4 = page("history.list", q, doc["fingerprint"], u64(2) + OID["t0"] + b"\2" + u32(1))
    ex("history.list.fragment-1", "codec", send=call("history.list", q), note="One row in two fragments.",
       reply=result({"version": doc, "rows": [f1], "next": tok4}))
    ex("history.list.fragment-2", "codec", send=call("history.list", dict(hist, at={"frontier": doc["heads"]}, page=tok4)),
       reply=result({"version": doc, "rows": [f2]}))
    kinds = [{"delete": {"pos": 1, "len": 1}}, {"undo": {"target_author": P.hex(), "target_intent": row["intent"]}},
             {"revert": {"targets": [OID["t0"].hex()]}}]
    bare = {k: v for k, v in row.items() if k != "grant"}
    ex("history.list.kinds", "codec", send=call("history.list", hist), note="The other payloads, in one document's rows.",
       reply=result({"version": doc, "rows": [dict(x, payload=k) for x, k in zip((timed(row), row, bare), kinds)]}))

    anchors = {"branch": MAIN, "at": "tip"}
    av = version([ac2])
    arow = {"id": ac2.hex(), "name": "at-t0", "message": "", "frontier": version([OID["t0"]])}
    ex("anchor.list", before=["anchor.create.at-t0"], send=call("anchor.list", anchors, "c2"),
       volatile=[REF, "result.anchors[0].frontier.frontier_ref"], reply=result({"version": av, "anchors": [arow]}, "c2"))
    ex("anchor.list.page-1", "codec", send=call("anchor.list", dict(anchors, name="at-t0")), note="The first of two that share a name.",
       reply=result({"version": av, "anchors": [dict(arow, frontier=wide(65, b"anchor"))],
                     "next": page("anchor.list", dict(anchors, name="at-t0"), av["fingerprint"], u64(4) + ac2)}))

    grants = grant_rows()
    gv = version([OID["gH"]])
    vol = [REF, "result.governance.frontier_ref"]
    ex("identity.grants", send=call("identity.grants", {"at": "tip"}), volatile=vol,
       reply=result({"version": gv, "governance": gv, "rows": [grants["g1"], grants["gH"]]}))
    ex("identity.grants.key", send=call("identity.grants", {"at": "tip", "grantee": KEY["K"].hex()}), volatile=vol,
       reply=result({"version": gv, "governance": gv, "rows": [grants["gH"]]}))
    q = {"at": "tip"}
    ex("identity.grants.page-1", limits=one, send=call("identity.grants", q), volatile=vol,
       reply=result({"version": gv, "governance": gv, "rows": [grants["g1"]],
                     "next": page("identity.grants", q, gv["fingerprint"], u64(1) + OID["gH"] + b"\0" + u32(0))}))
    rv = version([OID["r1"]])
    listed = json.loads(json.dumps(grants["g2"]))
    listed["payload"]["grant"]["authors"] = [{"actor": "%064x" % (i + 1), "kind": k, "label": k} for i, k in enumerate(
        ("agent", "external_editor", "plugin", "peer"))]
    ex("identity.grants.kinds", "codec", send=call("identity.grants", q), note="The other forms of a grant and a revocation.",
       reply=result({"version": rv, "governance": rv, "rows": [listed, grants["g4"], grants["r1"], dict(
           grants["r1"], payload={"revocation": {"grant": OID["g2"].hex(), "reason": "lease_expired"}})]}))

    ex("branch.alias.list", send=call("branch.alias.list", {}),
       reply=result({"aliases": [{"branch": MAIN, "name": "main", "more": False}]}))
    f2 = h(P5["alias_fingerprints"]["F2"]["fingerprint"])
    tok5 = token(3, f2 + u32(1) + u32(2))
    ex("branch.alias.list.page-1", "codec", send=call("branch.alias.list", {}), note="P5's table F2, cut inside the name draft.",
       reply=result({"aliases": [{"branch": "43" * 16, "name": "Zeta", "more": False},
                                 {"branch": "42" * 16, "name": "dr", "more": True}], "next": tok5}))
    ex("branch.alias.list.page-2", "codec", send=call("branch.alias.list", {"page": tok5}),
       reply=result({"aliases": [{"branch": "42" * 16, "name": "aft", "more": False},
                                 {"branch": MAIN, "name": "main", "more": False}]}))
    ex("branch.alias.list.changed", send=call("branch.alias.list", {"page": tok5}),
       reply=error("PageCursorInvalid:AliasesChanged"))
    ex("branch.alias.resolve", send=call("branch.alias.resolve", {"name": "main"}), reply=result({"branch": MAIN}))
    ex("branch.alias.resolve.none", send=call("branch.alias.resolve", {"name": "draft"}), reply=result({}))

    inc = {"branch": MAIN, "at": {"frontier": [c0]}, "ops": [c0, m1, "0" * 64]}
    ex("view.inclusion", send=call("view.inclusion", inc), volatile=[REF],
       reply=result({"version": version([OID["c0"]]), "answers": [
           {"state": "included", "visible": True}, {"state": "committed_after", "visible": True},
           {"state": "unknown", "visible": False}]}))


def grant_rows():
    kinds = {v: k.replace(" ", "_") for k, v in p5.KIND.items()}
    out = {}
    for n in ("g1", "g2", "g4", "gH", "r1"):
        o = LG.op[n]
        row = {"op_id": OID[n].hex(), "signer": o["signer"].hex(), "intent": o["intent"].hex(),
               "parents": [x.hex() for x in o["parents"]], "auth_deps": [x.hex() for x in o["auth_deps"]]}
        if n == "r1":
            row["payload"] = {"revocation": {"grant": o["revokes"].hex(), "reason": "revoked"}}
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


def streams():
    W = 2097152
    C = {"store": "store_C7"}
    c0 = OID["c0"]
    before = [[OID[n]] for n in ("g1", "g4", "c0", "t0")]
    v0 = version([OID["t0"]])
    run = {"op": OID["t0"].hex(), "offset": 0, "len": 2, "author": P.hex()}
    cur0 = cursor(before, v0, c0)
    open_ = {"branch": MAIN, "scope": {"doc": c0.hex()}, "window_bytes": W}
    ex("stream.open.doc", send=call("stream.open", open_), reply=result({"subscription": 1, "window_bytes": W}),
       note="The store's four ops were delivered one by one, so the cut is after commit 4.",
       volatile=["pushes[0].params.version.frontier_ref", "pushes[2].params.cursor"],
       pushes=[push("snapshot.begin", subscription=1, message="1", version=v0),
               push("snapshot.part", subscription=1, message="2", part=0, content={"text": {"text": "ab", "runs": [run]}}),
               push("snapshot.end", subscription=1, message="3", parts=1, bytes=str(32 + 2 + 72), cursor=cur0,
                    fingerprint=v0["fingerprint"])], **C)
    _, p = params_of("C7", KEY["D2"], 1)
    ops = built("C7")
    v1 = version(ops)
    cur1 = cursor(before + [ops], v1, c0)
    insert = {"pos": 1, "op": ops[1].hex(), "offset": 0, "len": 1, "author": P.hex(), "text": "\U0001f642"}
    ex("stream.commit", before=["stream.open.doc"], send=call("doc.edit", p, "c2"), reply=dict(edit_answer(p), id="c2"),
       volatile=[REF2, "pushes[1].params.cursor"],
       pushes=[push("stream.part", subscription=1, message="4", part=0, content={"text": [
           {"delete": {"pos": 1, "len": 1}}, {"insert": insert}]}),
           push("commit.end", subscription=1, message="5", parts=1, cursor=cur1, fingerprint=v1["fingerprint"])], **C)
    use = {"params.applied_cursor": "stream.open.doc#pushes[2].params.cursor"}
    O = ["stream.open.doc"]
    ack = {"subscription": 1, "consumed_message": "3"}
    ex("stream.ack", before=O, use=use, send=call("stream.ack", dict(ack, applied_cursor=cur0), "c2"), reply=result({}, "c2"), **C)
    ex("stream.ack.credit-only", before=O, send=call("stream.ack", dict(ack, consumed_message="2"), "c2"), reply=result({}, "c2"), **C)
    ex("stream.ack.ahead", before=O, send=call("stream.ack", dict(ack, consumed_message="4"), "c2"),
       reply=error("InvalidAck", {"sent": "3"}, "c2"), **C)
    ex("stream.ack.no-subscription", send=call("stream.ack", ack), reply=invalid("subscription", "Value"), **C)
    ex("stream.close", before=O, send=call("stream.close", {"subscription": 1}, "c2"), reply=result({}, "c2"), **C)
    resume = {"branch": MAIN, "scope": {"doc": c0.hex()}, "cursor": cur0, "frontier_fingerprint": v0["fingerprint"],
              "window_bytes": W}
    use = {"params.cursor": "stream.open.doc#pushes[2].params.cursor"}
    S = O + ["stream.close"]
    ok = result({"subscription": 2, "window_bytes": W}, "c3")
    ex("stream.resume", before=S, use=use, send=call("stream.resume", resume, "c3"), reply=ok,
       note="Nothing was committed after the cursor, so nothing is pushed.", **C)
    ex("stream.resume.scope", before=S, use=use, send=call("stream.resume", dict(resume, scope="tree"), "c3"),
       reply=error("CursorInvalid:ScopeMismatch", id_="c3"), **C)
    ex("stream.resume.state", before=S, use=use, reply=error("CursorInvalid:StateMismatch", id_="c3"),
       send=call("stream.resume", dict(resume, frontier_fingerprint="0" * 64), "c3"), **C)
    ex("stream.resume.generation", reply=error("CursorInvalid:NewGeneration"), note="A cursor of another generation.",
       send=call("stream.resume", dict(resume, cursor=cursor(before, v0, c0, b"\0" * 16))), **C)
    ex("stream.resume.damaged", reply=invalid("cursor", "Token"),
       send=call("stream.resume", dict(resume, cursor=b64(b"\1\1" + bytes(217)))), **C)
    for code in ("PrefixMismatch", "Evicted", "AheadOfHead"):
        ex("stream.resume." + code, "codec", send=call("stream.resume", resume), reply=error("CursorInvalid:" + code))
    ex("stream.resume.limit", "codec", send=call("stream.resume", resume), reply=error("ResourceExhausted:Subscriptions"))
    ex("stream.open.wide", send=call("stream.open", dict(open_, scope="repository")), reply=invalid("scope", "Unsupported"))
    ex("stream.open.window", send=call("stream.open", dict(open_, window_bytes=W - 1)), reply=invalid("window_bytes", "Value"))
    ex("stream.open.second", before=O, limits={"subscriptions": 1}, send=call("stream.open", open_, "c2"),
       reply=error("ResourceExhausted:Subscriptions", id_="c2"), **C)

    c0n = {"id": c0.hex(), "parent": ROOT, "name": "notes.md", "kind": "doc"}
    m1n = {"id": OID["m1"].hex(), "parent": ROOT, "name": "a.md", "kind": "doc"}
    s_commits = [[OID[n]] for n in ("g1", "gH", "c0", "t0", "m1")]
    tv = version([OID["m1"]])
    ex("stream.open.tree", send=call("stream.open", dict(open_, scope="tree")), reply=result({"subscription": 1, "window_bytes": W}),
       volatile=["pushes[0].params.version.frontier_ref", "pushes[2].params.cursor"],
       pushes=[push("snapshot.begin", subscription=1, message="1", version=tv),
               push("snapshot.part", subscription=1, message="2", part=0, content={
                   "tree": sorted([c0n, m1n], key=lambda n: n["id"])}),
               push("snapshot.end", subscription=1, message="3", parts=1, bytes=str(32 + 65 * 2 + 12),
                    cursor=cursor(s_commits, tv), fingerprint=tv["fingerprint"])])
    _, p = params_of("T5", KEY["K"], 5)
    op = tree_op(p, move(node=OID["m1"], parent=b"\xff" * 32, name="a.md"))
    nv = version([op])
    place = {"parent": ROOT, "name": "a.md"}
    ex("stream.commit.tree", before=["stream.open.tree"], send=call("tree.delete", p, "c2"), volatile=[REF2, "pushes[1].params.cursor"],
       reply=dict(answer(receipt(p, [(op, True)]), [op]), id="c2"),
       pushes=[push("stream.part", subscription=1, message="4", part=0, content={"tree": [
           {"id": OID["m1"].hex(), "kind": "doc", "before": place, "after": dict(place, parent=TRASH)}]}),
           push("commit.end", subscription=1, message="5", parts=1, cursor=cursor(s_commits + [[op]], nv),
                fingerprint=nv["fingerprint"])])
    made = {"id": op.hex(), "kind": "dir", "after": {"parent": ROOT, "name": "new"}}
    ex("stream.part.tree", "codec", note="A node created, and one whose creation was undone.",
       pushes=[push("stream.part", subscription=1, message="6", part=0, content={"tree": [made]}),
               push("stream.part", subscription=1, message="7", part=1, content={"tree": [
                   {"id": op.hex(), "kind": "dir", "before": made["after"]}]})])
    ex("stream.commit.unseen", "codec", note="A commit with no visible change in this scope moves the version.",
       pushes=[push("commit.end", subscription=1, message="8", parts=0, cursor=cur1, fingerprint=v1["fingerprint"])])
    ex("stream.reset.snapshot", "codec", note="W5.", pushes=[
        push("snapshot.begin", subscription=3, message="1", version=wide(65, b"wide")),
        push("stream.reset", subscription=3, message="2", code="SnapshotTooLarge", detail={"limit": "67108864"})])
    for code in ("ScopeMismatch", "NewGeneration", "PrefixMismatch", "Evicted", "AheadOfHead", "StateMismatch"):
        ex("stream.reset." + code, "codec", pushes=[push("stream.reset", subscription=1, message="9",
                                                         code="CursorInvalid:" + code, detail={})])


def pipe():
    line = lambda id_, event, note=None: ex("pipe." + id_, "codec", pipe={"event": event}, note=note)
    line("opening", "opening")
    line("ready", "ready")
    for code in ("StoreMissing", "StoreLocked", "LocksUnsupported", "StoreCorrupt", "StoreIo", "CounterOverflow",
                 "PinMismatch", "LimitsLowered", "DerivedMissing", "DeviceKeyUnavailable"):
        line(code, {"failed": {"code": code, "detail": {}}})
    line("SchemaUnsupported", {"failed": {"code": "SchemaUnsupported", "detail": {"found": 9}}})
    path = b64(b"/home/u/.deve/run")
    for reason in ("Missing", "NotADirectory", "Owner", "Mode", "Acl", "NameInUse"):
        line("EndpointRefused." + reason, {"failed": {"code": "EndpointRefused", "detail": {"path": path, "reason": reason}}})
    line("EndpointRefused.TooLong", {"failed": {"code": "EndpointRefused", "detail": {
        "path": path, "reason": "TooLong", "length": 104}}})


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
    doc = {"spec": "docs/work/2-p6-wire.md", "stores": stores, "examples": EXAMPLES}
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
