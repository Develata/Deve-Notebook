#!/usr/bin/env python3
"""Checks the P6 wire document and its examples (docs/work/2-p6-wire.md, part 0 of P6).

Standard library only. It shares no code with gen.py and imports nothing from it: the JSON reader,
the decoder, the request encoder and the receipt fingerprint below are written from the specs. The
document's own tables are the schema. Anything it cannot parse is an error.

    check.py              check the document and every example
    check.py --sizes      print the widest cases, for the document's "Sizes" table
    check.py --controls   damage the inputs one rule at a time; every damage must be found
"""

import base64
import copy
import hashlib
import json
import os
import re
import struct
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.normpath(os.path.join(HERE, "..", "..", "..", ".."))
DOC = os.path.join(REPO, "docs", "work", "2-p6-wire.md")
S2 = os.path.join(REPO, "docs", "work", "2-s2.md")
CODE_RS = os.path.join(REPO, "crates", "deve-model", "src", "code.rs")
EXAMPLES = os.path.join(HERE, "examples.json")
S2_VECTORS = os.path.join(REPO, "docs", "research", "2026-12-02-s2-vectors", "vectors.json")
B5_VECTORS = os.path.join(REPO, "docs", "research", "2026-11-24-b5-vectors", "vectors.json")

MESSAGE_LIMIT = 2 * 1024 * 1024
COMPONENTS_LIMIT = 2_093_056
CALL_ID = re.compile(r"[A-Za-z0-9._:-]{1,128}\Z")
ZERO32, ONES32 = "00" * 32, "ff" * 32

# Every domain tag of the repository: B5's five, S2's four, P6's two.
TAGS = [b"deve-notebook." + t + b"\0" for t in (
    b"repo-id", b"op-id", b"op-sig", b"enrol-digest", b"enrol-sig", b"request-digest", b"local-session",
    b"receipt", b"delivery", b"endpoint", b"token")]


class Bad(Exception):
    """The document or an example breaks a rule."""


def need(ok, text):
    if not ok:
        raise Bad(text)


# ------------------------------------------------------------------ JSON, strictly
class Syntax(Exception):
    pass


class Num(str):
    """A number's source text."""


class Str(str):
    """A string; `lone` says that it holds a lone surrogate."""
    lone = False


class Obj(list):
    """The members in their order, repeated ones included."""

    def get(self, name):
        return [v for k, v in self if k == name]


NUMBER = re.compile(r"-?(?:0|[1-9][0-9]*)(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?")
PLAIN = re.compile(r'[^"\\\x00-\x1f]+')
ESCAPES = {'"': '"', "\\": "\\", "/": "/", "b": "\b", "f": "\f", "n": "\n", "r": "\r", "t": "\t"}


def parse_json(text):
    i = 0

    def space():
        nonlocal i
        while i < len(text) and text[i] in " \t\n\r":
            i += 1

    def string():
        nonlocal i
        i += 1
        units, lone = [], False
        while True:
            m = PLAIN.match(text, i)
            if m:
                units.append(m.group())
                i = m.end()
            if i >= len(text) or text[i] < " ":
                raise Syntax("string")
            if text[i] == '"':
                i += 1
                break
            e = text[i + 1:i + 2]
            if e in ESCAPES and e:
                units.append(ESCAPES[e])
                i += 2
                continue
            if e != "u" or not re.match(r"[0-9a-fA-F]{4}", text[i + 2:i + 6]):
                raise Syntax("escape")
            c = int(text[i + 2:i + 6], 16)
            i += 6
            if 0xD800 <= c < 0xDC00 and re.match(r"\\u[dD][c-fC-F][0-9a-fA-F]{2}", text[i:i + 6]):
                c = 0x10000 + ((c - 0xD800) << 10) + int(text[i + 2:i + 6], 16) - 0xDC00
                i += 6
            elif 0xD800 <= c < 0xE000:
                lone, c = True, 0xFFFD
            units.append(chr(c))
        s = Str("".join(units))
        s.lone = lone
        return s

    def value(depth):
        nonlocal i
        space()
        if i >= len(text):
            raise Syntax("end")
        c = text[i]
        if c == '"':
            return string()
        if c == "{":
            out = Obj()
            i += 1
            space()
            if text[i:i + 1] == "}":
                i += 1
                return out
            while True:
                space()
                if text[i:i + 1] != '"':
                    raise Syntax("member")
                k = string()
                space()
                if text[i:i + 1] != ":":
                    raise Syntax("colon")
                i += 1
                out.append((k, value(depth + 1)))
                space()
                c = text[i:i + 1]
                i += 1
                if c == "}":
                    return out
                if c != ",":
                    raise Syntax("object")
        if c == "[":
            out = []
            i += 1
            space()
            if text[i:i + 1] == "]":
                i += 1
                return out
            while True:
                out.append(value(depth + 1))
                space()
                c = text[i:i + 1]
                i += 1
                if c == "]":
                    return out
                if c != ",":
                    raise Syntax("array")
        for word, v in (("true", True), ("false", False), ("null", None)):
            if text.startswith(word, i):
                i += len(word)
                return v
        m = NUMBER.match(text, i)
        if not m:
            raise Syntax("value")
        i = m.end()
        return Num(m.group())

    v = value(0)
    space()
    if i != len(text):
        raise Syntax("trailing")
    return v


def quote(s):
    """The compact form of a string: the shortest escapes JSON requires."""
    short = {'"': '\\"', "\\": "\\\\", "\b": "\\b", "\t": "\\t", "\n": "\\n", "\f": "\\f", "\r": "\\r"}
    return '"' + "".join(short.get(c) or ("\\u%04x" % ord(c) if c < " " else c) for c in s) + '"'


def dump(v):
    """The compact form of a parsed value, its members in the order given."""
    if v is None:
        return "null"
    if v is True or v is False:
        return "true" if v else "false"
    if isinstance(v, Num):
        return str(v)
    if isinstance(v, str):
        return quote(v)
    if isinstance(v, Obj):
        return "{" + ",".join(quote(k) + ":" + dump(x) for k, x in v) + "}"
    return "[" + ",".join(dump(x) for x in v) + "]"


def width(v):
    return len((v if isinstance(v, str) and not isinstance(v, (Str, Num)) else dump(v)).encode())


def node(v):
    """A plain Python value as a parsed one."""
    return parse_json(json.dumps(v))


# ------------------------------------------------------------------ the document's tables
BUILTIN = {"bool", "u8", "u16", "u32", "u64", "Text", "Bytes", "Bytes32", "Signature", "Token", "PartData"}
HEX32 = {"OpId", "NodeId", "DocId", "RepoId", "ActorId", "SignerKey", "Digest"}
HEX16 = {"BranchId", "IntentId", "RequestId", "Judgment", "FrontierRef"}
TYPE = re.compile(r"(?:(list|set)<(\w+)>|(\w+))(?:\[(\d+)\.\.(\d*)\])?\Z")


class Doc:
    def __init__(self, text):
        self.types, self.params, self.results, self.pushes = {}, {}, {}, {}
        self.errors, self.sizes, self.start = {}, [], {}
        self.shared = {}  # a method's result type, where it has a name
        self.text = text
        lines = text.split("\n")
        here, part, i = None, None, 0
        while i < len(lines):
            line = lines[i]
            if line.startswith("#"):
                here = part = None
                m = re.match(r"### (Type|Method|Push) `([\w.]+)`$", line)
                if m:
                    here = (m.group(1), m.group(2))
                    need(here[1] not in self.types and here[1] not in self.params and here[1] not in self.pushes,
                         "%s is defined twice" % here[1])
                    if here[0] == "Method":
                        self.params[here[1]] = self.results[here[1]] = None
                else:
                    need(not line.startswith(("### Type", "### Method", "### Push")), "a heading: " + line)
                i += 1
                continue
            m = re.match(r"\*\*(Params|Result):\*\*(.*)$", line)
            if m and here and here[0] == "Method":
                part, rest = m.group(1), m.group(2).strip()
                into = self.params if part == "Params" else self.results
                if rest == "`Command`, then":
                    into[here[1]] = [("@", "Command", False)]
                elif rest:
                    m = re.match(r"`(\w+)`$", rest)
                    need(m, "%s: %s" % (here[1], line))
                    into[here[1]] = m.group(1)
                else:
                    into[here[1]] = []
                i += 1
                continue
            if not line.startswith("|"):
                i += 1
                continue
            rows = []
            while i < len(lines) and lines[i].startswith("|"):
                rows.append([c.strip() for c in re.split(r"(?<!\\)\|", lines[i])[1:-1]])
                i += 1
            need(len(rows) >= 2 and all(re.match(r"-+$", c) for c in rows[1]), "a table near line %d" % i)
            need(len({len(r) for r in rows}) == 1, "a table with uneven rows near line %d" % i)
            self.table(here, part, rows[0], rows[2:])
        for name, fields in list(self.params.items()) + list(self.results.items()):
            need(fields is not None, "%s lacks its params or its result" % name)
        for group in (self.params, self.results):
            for name, f in group.items():
                if isinstance(f, str):
                    need(f in self.types and self.types[f][0] == "struct", "%s names %s" % (name, f))
                    group[name] = self.types[f][1]
                    if group is self.results:
                        self.shared[name] = f
                elif f and f[0][0] == "@":
                    group[name] = self.types["Command"][1] + f[1:]
        for kind, rows in self.types.values():
            for _, t, _ in rows:
                self.known(t)
        for group in (self.params, self.results, self.pushes):
            for rows in group.values():
                for _, t, _ in rows:
                    self.known(t)

    def known(self, t):
        if t is None:
            return
        m = TYPE.match(t)
        need(m, "a type: %r" % t)
        base = m.group(2) or m.group(3)
        need(base in BUILTIN | HEX32 | HEX16 or base in self.types, "an undefined type: %s" % base)
        need(not m.group(4) or m.group(1) or base == "Text", "a bound on %s" % t)

    def table(self, here, part, head, rows):
        code = lambda c: re.match(r"`([^`]+)`$", c)
        if head == ["Field", "Type", "Meaning"]:
            need(here, "a Field table outside a definition")
            out = []
            for name, t, _ in rows:
                n, ty = code(name), code(t)
                need(n and ty and re.match(r"[a-z_0-9]+\??$", n.group(1)), "%s: the row %s" % (here, name))
                out.append((n.group(1).rstrip("?"), ty.group(1), n.group(1).endswith("?")))
            need(len({n for n, _, _ in out}) == len(out), "%s: a field twice" % (here,))
            if here[0] == "Type":
                need(here[1] not in self.types, "%s has two tables" % here[1])
                self.types[here[1]] = ("struct", out)
            elif here[0] == "Push":
                need(here[1] not in self.pushes, "%s has two tables" % here[1])
                self.pushes[here[1]] = out
            else:
                into = self.params if part == "Params" else self.results
                need(part and isinstance(into[here[1]], list) and len(into[here[1]]) <= 1
                     and (not into[here[1]] or into[here[1]][0][0] == "@"), "%s: a table too many" % here[1])
                into[here[1]] += out
        elif head == ["Variant", "Content", "Meaning"]:
            need(here and here[0] == "Type" and here[1] not in self.types, "a Variant table near %s" % (here,))
            out = []
            for name, t, _ in rows:
                n, ty = code(name), code(t)
                need(n and (ty or t == "—"), "%s: the row %s" % (here, name))
                out.append((n.group(1), ty.group(1) if ty else None, False))
            need(len({n for n, _, _ in out}) == len(out), "%s: a variant twice" % (here,))
            self.types[here[1]] = ("choice", out)
        elif head[:2] == ["Code", "Carried as"]:
            for c, carried, number, detail, _, connection, assembly in rows:
                c, d = code(c), code(detail)
                need(c and c.group(1) not in self.errors, "an error row: %s" % c)
                ways = carried.split(", ")
                need(set(ways) <= {"error", "reset", "close"}, "carried as %s" % carried)
                need((number == "—") == ("error" not in ways), "%s: its number" % c.group(1))
                need(("close" in ways) <= (connection == "closed"), "%s: a close leaves it open" % c.group(1))
                need(connection in ("same", "closed") and assembly.startswith(("same", "gone")), c.group(1))
                need(connection != "closed" or assembly == "gone", "%s: an assembly outlives its connection" % c.group(1))
                self.errors[c.group(1)] = (ways, None if number == "—" else int(number), d and d.group(1))
        elif head == ["Case", "Bound", "Widest"]:
            self.sizes = [(c, int(b.replace(",", "")), w) for c, b, w in rows]
        elif head == ["Start code", "Detail"]:
            for names, detail in rows:
                for n in re.findall(r"`(\w+)`", names):
                    self.start[n] = set(re.findall(r"`(\w+)`", detail))


# ------------------------------------------------------------------ the params decoder
class Fault(Exception):
    """An InvalidParams error, or another -32602 code with its detail."""

    def __init__(self, field, rule, code="InvalidParams", detail=None):
        super().__init__(field, rule, code)
        self.code = code
        self.detail = detail if detail is not None else {"field": field, "rule": rule}


def b64(s):
    if not re.match(r"(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?\Z", s):
        return None
    raw = base64.b64decode(s)
    return raw if base64.b64encode(raw).decode() == s else None


class Decoder:
    """Decodes a parsed value by the document's schema, in the document's order of checks."""

    def __init__(self, doc, bounds=None, seen=None):
        self.doc, self.bounds, self.seen = doc, bounds or (lambda *_: None), seen

    def struct(self, fields, v, path, where, root="params"):
        at = path or root
        if v is None:
            raise Fault(at, "Null")
        if not isinstance(v, Obj):
            raise Fault(at, "Type")
        names = [n for n, _, _ in fields]
        if any(k not in names for k, _ in v):
            raise Fault(at, "Unknown")
        for n in names:
            if len(v.get(n)) > 1:
                raise Fault(path + "." + n if path else n, "Duplicate")
        out = {}
        for n, t, optional in fields:
            p = path + "." + n if path else n
            got = v.get(n)
            if self.seen is not None and optional:
                self.seen.add((where, n, bool(got)))
            if not got:
                if not optional:
                    raise Fault(p, "Missing")
                continue
            out[n] = self.value(t, got[0], p)
            self.bounds(where, n, out[n], p, got[0])
        return out

    def value(self, t, v, path):
        m = TYPE.match(t)
        many, item, one, low, high = m.groups()
        if v is None:
            raise Fault(path, "Null")
        if many:
            if not isinstance(v, list) or isinstance(v, Obj):
                raise Fault(path, "Type")
            if low and not int(low) <= len(v) <= (int(high) if high else len(v)):
                raise Fault(path, "Length")
            out = [self.value(item, x, "%s[%d]" % (path, i)) for i, x in enumerate(v)]
            if many == "set":
                for i in range(1, len(out)):
                    if bytes.fromhex(out[i - 1]) >= bytes.fromhex(out[i]):
                        raise Fault("%s[%d]" % (path, i), "Order")
            return out
        if one == "bool":
            if v is not True and v is not False:
                raise Fault(path, "Type")
            return v
        if one in ("u8", "u16", "u32"):
            if not isinstance(v, Num):
                raise Fault(path, "Type")
            if not re.match(r"(?:0|[1-9][0-9]*)\Z", v) or int(v) >= 1 << int(one[1:]):
                raise Fault(path, "Integer")
            return int(v)
        if one in self.doc.types:
            kind, rows = self.doc.types[one]
            if kind == "struct":
                return self.struct(rows, v, path, one)
            if isinstance(v, str) and not isinstance(v, Num):
                if v.lone:
                    raise Fault(path, "Surrogate")
                name, content = v, None
            elif isinstance(v, Obj) and len(v) == 1:
                name, content = v[0]
            else:
                raise Fault(path, "Type")
            row = [r for r in rows if r[0] == name]
            if not row or (row[0][1] is None) != isinstance(v, str):
                raise Fault(path, "Variant")
            if self.seen is not None:
                self.seen.add((one, name))
            return name if row[0][1] is None else {name: self.value(row[0][1], content, path + "." + name)}
        if not isinstance(v, str) or isinstance(v, Num):
            raise Fault(path, "Type")
        if v.lone:
            raise Fault(path, "Surrogate")
        if one == "Text":
            if low and not int(low) <= len(v.encode()) <= (int(high) if high else 1 << 62):
                raise Fault(path, "Length")
        elif one == "u64":
            if not re.match(r"(?:0|[1-9][0-9]*)\Z", v) or int(v) >= 1 << 64:
                raise Fault(path, "Integer")
        elif one in HEX32 or one in HEX16:
            if not re.match(r"[0-9a-f]{%d}\Z" % (64 if one in HEX32 else 32), v):
                raise Fault(path, "Hex")
        elif one != "PartData":
            raw = b64(v)
            if raw is None or len(raw) != {"Bytes32": 32, "Signature": 64}.get(one, len(raw)):
                raise Fault(path, "Base64")
        return str(v)


TREE_NODE = {"tree.rename", "tree.move", "tree.delete", "tree.restore"}
TREE_NAME = {"doc.create", "dir.create", "tree.rename"}


def command_bounds(where, name, v, path, raw):
    """P5-0's field bounds and the others this document puts on one field."""
    if name == "method_version" and v != 1:
        raise Fault(path, "Value")
    if name == "node" and where in TREE_NODE and v in (ZERO32, ONES32):
        raise Fault(path, "ReservedNode")
    if name == "name" and where in TREE_NAME:
        if not 1 <= len(v.encode()) <= 255 or "/" in v or "\0" in v or v in (".", ".."):
            raise Fault(path, "InvalidName")
    if name == "name" and where == "anchor.create" and not 1 <= len(v.encode()) <= 255:
        raise Fault(path, "InvalidName")
    if name == "message" and where == "anchor.create" and len(v.encode()) > 16384:
        raise Fault(path, "MessageTooLong")
    if name == "name" and where in ("branch.alias.put", "branch.alias.remove") and v == "main":
        raise Fault(None, None, "AliasReserved", {})
    if name == "input" and where == "doc.edit":
        if "whole" in v:
            raise Fault(path + ".whole", "Unsupported")
        end = 0
        for i, s in enumerate(v["splices"]):
            if s["pos"] < end:
                raise Fault(None, None, "SplicesOutOfOrder", {"index": i})
            end = s["pos"] + s["len"]
    if name == "section" and v not in (1, 2):
        raise Fault(path, "Value")
    if name == "components" and where == "tree.resolve" and width(raw) > COMPONENTS_LIMIT:
        raise Fault(path, "Length")
    if where in ("stream.open", "stream.resume"):
        if name == "scope" and v != "tree" and "doc" not in v:
            raise Fault(path, "Unsupported")
        if name == "window_bytes" and v < MESSAGE_LIMIT:
            raise Fault(path, "Value")


# ------------------------------------------------------------------ the steps a message goes through
class Answer(Exception):
    """What the host answers before any state is read: an error, a close, or nothing."""

    def __init__(self, id_, code, detail, close=False):
        super().__init__(code)
        self.id, self.code, self.detail, self.close = id_, code, detail, close


WRITES = None  # the write calls, from the document


def steps(doc, text, hello_done, binary=False):
    """Steps 1 to 10. Returns (id, method, decoded params) or raises Answer."""
    if len(text.encode()) > MESSAGE_LIMIT:
        raise Answer(None, "MessageTooLarge", {"limit": MESSAGE_LIMIT}, True)
    refuse = lambda reason, id_=None: Answer(id_, "InvalidRequest", {"reason": reason})
    if binary:
        raise refuse("Binary")
    try:
        msg = parse_json(text)
    except Syntax:
        raise Answer(None, "ParseError", {})
    if not isinstance(msg, Obj):
        raise refuse("Batch" if isinstance(msg, list) else "NotObject")
    if len({k for k, _ in msg}) != len(msg):
        raise refuse("Duplicate")
    if not msg.get("id"):
        raise Answer(None, None, None)
    id_ = msg.get("id")[0]
    if not isinstance(id_, Str) or id_.lone or not CALL_ID.match(id_):
        raise Answer(None, "InvalidCallId", None, True)
    if any(k not in ("jsonrpc", "id", "method", "params") for k, _ in msg):
        raise refuse("Unknown", id_)
    version = msg.get("jsonrpc")
    if not version or not isinstance(version[0], Str) or version[0] != "2.0":
        raise refuse("Version", id_)
    method = msg.get("method")
    if not method or not isinstance(method[0], Str) or method[0].lone:
        raise refuse("Method", id_)
    method = str(method[0])
    if not hello_done and method != "hello":
        raise Answer(id_, "HelloRequired", {})
    if hello_done and method == "hello":
        raise refuse("HelloRepeated", id_)
    if method not in doc.params:
        raise Answer(id_, "MethodNotFound", {})
    fields = doc.params[method]
    decode = Decoder(doc, command_bounds)
    try:
        if not msg.get("params"):
            raise Fault("params", "Missing")
        params = msg.get("params")[0]
        if method == "hello" and isinstance(params, Obj) and len(params.get("version")) == 1:
            v = decode.value("u32", params.get("version")[0], "version")
            if v != 1:
                raise Answer(id_, "IncompatibleClient", {"reason": {"version": {"supported": [1]}}}, True)
        return id_, method, decode.struct(fields, params, "", method)
    except Fault as f:
        raise Answer(id_, f.code, f.detail)


# ------------------------------------------------------------------ the request's bytes, S2 §1.4
def u16(n):
    return struct.pack(">H", n)


def u32(n):
    return struct.pack(">I", n)


def u64(n):
    return struct.pack(">Q", n)


def lp(b):
    return u32(len(b)) + b


def ids(v):
    return u32(len(v)) + b"".join(map(bytes.fromhex, v))


def request_bytes(method, p):
    h = bytes.fromhex
    head = u16(1) + h(p["repo"])
    if method == "entry.submit":
        return head + b"\x02" + u32(len(p["frames"])) + b"".join(lp(b64(f)) for f in p["frames"])
    out = head + b"\x01" + lp(method.encode()) + u16(p["method_version"]) + h(p["author"])
    base = lambda: h(p["branch"]) + ids(p["base"]) + h(p["intent"])
    if method in ("doc.create", "dir.create"):
        out += h(p["parent"]) + base() + lp(p["name"].encode())
    elif method == "tree.rename":
        out += h(p["node"]) + base() + lp(p["name"].encode())
    elif method in ("tree.move", "tree.restore"):
        out += h(p["node"]) + base() + h(p["dst"])
    elif method == "tree.delete":
        out += h(p["node"]) + base()
    elif method == "doc.edit":
        splices = p["input"]["splices"]
        out += h(p["doc"]) + base() + bytes([p["merge"]]) + b"\x01" + u32(len(splices))
        out += b"".join(u32(s["pos"]) + u32(s["len"]) + lp(s["text"].encode()) for s in splices)
    elif method == "anchor.create":
        out += base() + lp(p["name"].encode()) + lp(p["message"].encode())
    elif method == "undo.intent":
        out += base() + h(p["target_author"]) + h(p["target_intent"])
    elif method == "redo.ops":
        out += base() + ids(p["targets"])
    elif method == "branch.alias.put":
        out += lp(p["name"].encode()) + (b"\x01" + h(p["expected"]) if "expected" in p else b"\0")
        out += h(p["to"]) + h(p["intent"])
    elif method == "branch.alias.remove":
        out += lp(p["name"].encode()) + h(p["expected"]) + h(p["intent"])
    else:
        raise Bad("no encoding for " + method)
    return out


class Reader:
    """Strict decoding of assembled bytes. Its faults name the request, or the field whose value is wrong."""

    def __init__(self, b):
        self.b, self.i = b, 0

    def take(self, n):
        if self.i + n > len(self.b):
            raise Fault("request", "Length")
        self.i += n
        return self.b[self.i - n:self.i]

    def num(self, n):
        return int.from_bytes(self.take(n), "big")

    def hex(self, n):
        return self.take(n).hex()

    def text(self):
        raw = self.take(self.num(4))
        try:
            return raw.decode("utf-8")
        except UnicodeDecodeError:
            raise Fault("request", "Utf8")

    def set(self):
        out = [self.hex(32) for _ in range(self.num(4))]
        if any(a >= b for a, b in zip(out, out[1:])):
            raise Fault("request", "Order")
        return out

    def choice(self, name, *values):
        tag = self.num(1)
        if tag not in values:
            raise Fault("request." + name, "Variant")
        return tag


ORDER = {
    "doc.create": "parent B name", "dir.create": "parent B name", "tree.rename": "node B name",
    "tree.move": "node B dst", "tree.delete": "node B", "tree.restore": "node B dst", "doc.edit": "doc B merge input",
    "anchor.create": "B name message", "undo.intent": "B target_author target_intent", "redo.ops": "B targets",
    "branch.alias.put": "name ?expected to intent", "branch.alias.remove": "name expected intent",
}


def decode_request(b):
    """S2 §1.4's bytes to (method, fields), strictly, and then the command's own bounds."""
    r = Reader(b)
    if r.num(2) != 1:
        raise Fault("request.version", "Value")
    p = {"repo": r.hex(32)}
    if r.choice("form", 1, 2) == 2:
        p["frames"] = [base64.b64encode(r.take(r.num(4))).decode() for _ in range(r.num(4))]
        if not p["frames"]:
            raise Fault("request", "Length")
        method = "entry.submit"
    else:
        method = r.text()
        if method not in ORDER:
            raise Fault(None, None, "MethodNotFound", {})
        p["method_version"] = r.num(2)
        if p["method_version"] != 1:
            raise Fault("request.method_version", "Value")
        p["author"] = r.hex(32)
        for f in ORDER[method].split():
            if f == "B":
                p["branch"], p["base"], p["intent"] = r.hex(16), r.set(), r.hex(16)
            elif f == "?expected":
                if r.choice("expected", 0, 1):
                    p["expected"] = r.hex(16)
            elif f == "merge":
                p[f] = r.choice(f, 0, 1) == 1
            elif f == "input":
                if r.choice(f, 1, 2) == 2:
                    p[f] = {"whole": r.text()}
                else:
                    p[f] = {"splices": [{"pos": r.num(4), "len": r.num(4), "text": r.text()} for _ in range(r.num(4))]}
            elif f == "targets":
                p[f] = r.set()
            elif f in ("name", "message"):
                p[f] = r.text()
            else:
                p[f] = r.hex(16 if f in ("expected", "to", "intent", "target_intent") else 32)
    if r.i != len(b):
        raise Fault("request", "Trailing")
    for f in p:
        command_bounds(method, f, p[f], "request." + f, None)
    return method, p


def request_digest(b):
    return hashlib.sha256(TAGS[5] + b).hexdigest()


# ------------------------------------------------------------------ what a typed value must also satisfy
def check_version(v):
    need(("heads" in v) == (v["count"] <= 64), "a version's heads: %s" % v["count"])
    if "heads" in v:
        need(len(v["heads"]) == v["count"], "a version's count")
        need(hashlib.sha256(ids(v["heads"])).hexdigest() == v["fingerprint"], "a version's fingerprint")


def check_receipt(r, codes, form):
    n, size = int(r["op_count"]), int(r["detail_bytes"])
    need(len(r["ops"]) == min(n, 1024), "a receipt's inline ops")
    need(("detail" in r) == (size <= 65536), "a receipt's inline detail")
    rejected = r["state"] != "committed"
    body = u64(n)
    if rejected:
        j = r["state"]["rejected"]
        need(n == 0, "a rejected receipt lists ops")
        need(j["code"] in codes and codes[j["code"]] is not None, "%s is no recorded code" % j["code"])
        need(codes[j["code"]] == r["detail_tag"], "%s: its detail tag" % j["code"])
        f = j.get("failing")
        body = lp(j["code"].encode()) + (b"\0" if f is None else b"\x01" + u32(f["index"]) + (
            b"\x01" + bytes.fromhex(f["op"]) if "op" in f else b"\0"))
    else:
        need(r["detail_tag"] in (0, 1, 2, 3, 4), "a committed receipt's detail tag")
    if "detail" not in r or n > 1024:
        return
    detail = b64(r["detail"])
    need(len(detail) == size, "a receipt's detail length")
    head = b"\x01" + bytes.fromhex(r["digest"]) + bytes([form, 2 if rejected else 1])
    ops = b"".join(bytes.fromhex(e["op"]) + bytes([e["new"]]) for e in r["ops"])
    want = hashlib.sha256(TAGS[7] + head + body + u16(r["detail_tag"]) + u64(size) + ops + detail).hexdigest()
    need(want == r["fingerprint"], "a receipt's fingerprint")


TOKEN_WIDTH = {1: {32 + 16 + 32 + 16 + 1 + 32 + 8 + 32 + 32}, 3: {40}}


def check_token(s, kind):
    raw = b64(s)
    need(hashlib.sha256(TAGS[10] + raw[:-16]).digest()[:16] == raw[-16:], "a token's checksum")
    need(raw[0] == 1 and raw[1] == kind, "a token's version or kind")
    if kind in TOKEN_WIDTH:
        need(len(raw) - 18 in TOKEN_WIDTH[kind], "a token's length")
    return raw[2:-16]


def check_runs(text, runs):
    need(all(r["len"] for r in runs), "an empty run")
    need(sum(r["len"] for r in runs) == len(text), "runs that do not cover their text")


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
    "StoreStopped": "O5", "BuilderDefect": "P5-6 step 3, W14", "ResourceExhausted:Versions": "O5", "ResourceExhausted:Subscriptions": "O5",
}
ADDED_METHODS = {"frontier.heads": "O5"}
START_CODES = {"StoreMissing", "StoreLocked", "LocksUnsupported", "SchemaUnsupported", "StoreCorrupt", "PinMismatch",
               "LimitsLowered", "CounterOverflow", "StoreIo", "DeviceKeyUnavailable", "DerivedMissing",
               "EndpointRefused"}

# S2 §4.2's refusals; an example claims one in "covers".
REFUSALS = """duplicate member|duplicate member after unescaping|nested duplicate member|unknown member|
nested unknown member|unknown variant|wrong type|null|upper-case hex|short hex|base64 alphabet|base64 padding|
base64 pad bits|base64 whitespace|signature length|lone surrogate|negative integer|negative zero|fraction|exponent|
integer out of range|u64 as a number|u64 leading zero|u64 out of range|boolean as a number|set out of order|
set with a duplicate|splices out of order|missing member""".replace("\n", "").split("|")
EQUALS = ["surrogate pair", "member order and whitespace", "equivalent escapes", "no normalization"]


# ------------------------------------------------------------------ the examples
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


class Run:
    def __init__(self, doc_text, s2, code_rs, data, s2_vectors, b5):
        self.proof, self.keys = s2_vectors["sessions"]["S1"], b5["keys"]
        self.doc = Doc(doc_text)
        self.codes = recorded_codes(code_rs)
        self.s2, self.data = s2, data
        self.seen, self.used, self.covers = set(), set(), set()
        self.carried, self.rules, self.receipt_codes = set(), set(), set()

    def all(self):
        self.catalog()
        names = [e["id"] for e in self.data["examples"]]
        need(len(set(names)) == len(names), "an example ID twice")
        self.by_id = {e["id"]: e for e in self.data["examples"]}
        found = []
        for e in self.data["examples"]:
            try:
                self.example(e)
            except Fault as f:
                found.append("%s: the host's own message fails: %s" % (e["id"], f.detail))
            except (Bad, Syntax) as b:
                found.append("%s: %s" % (e["id"], b))
        need(not found, "\n".join(found))
        self.coverage()
        self.sizes()

    def catalog(self):
        d = self.doc
        want = s2_methods(self.s2) | set(ADDED_METHODS)
        need(set(d.params) == want, "methods: %s" % sorted(set(d.params) ^ want))
        want = s2_codes(self.s2) | set(ADDED_CODES)
        need(set(d.errors) == want, "codes: %s" % sorted(set(d.errors) ^ want))
        need(set(d.start) == START_CODES, "start codes: %s" % sorted(set(d.start) ^ START_CODES))
        for a in TAGS:
            for b in TAGS:
                need(a is b or not b.startswith(a), "domain tags: %s is a prefix of %s" % (a, b))
        need(set(d.pushes) == {"snapshot.begin", "snapshot.part", "snapshot.end", "stream.part", "commit.end",
                               "stream.reset"}, "pushes")
        close = re.findall(r"^\| (1\d{3}) \| (.*?) \|", d.text, re.M)
        need([c for c, _ in close] == ["1008", "1009", "1011", "1001"], "close codes")
        self.closes = {r: int(c) for c, row in close for r in re.findall(r"`(\w+)`", row)}
        need(set(self.closes) == {c for c, (ways, _, _) in d.errors.items() if "close" in ways}, "close reasons")
        need(all(len(r) <= 123 for r in self.closes), "a close reason over 123 bytes")

    def typed(self, t, v, path="result"):
        return Decoder(self.doc, seen=self.seen).value(t, v, path)

    def visit(self, form):
        def one(name, v):
            if name == "Version":
                check_version(v)
            elif name == "Receipt":
                check_receipt(v, self.codes, form)
                if v["state"] != "committed":
                    self.receipt_codes.add(v["state"]["rejected"]["code"])
            elif name in ("DocPart", "TextSlice"):
                check_runs(v["text"], v["runs"])
            elif name == "InsertChange":
                need(v["len"] == len(v["text"]) > 0, "an insert's length")
            elif name == "TreeChange":
                need(v.get("before") != v.get("after"), "a tree change that changes nothing")
            elif name == "SnapshotLimit":
                pass
            elif name in ("snapshot.end", "commit.end"):
                check_token(v["cursor"], 1)
            elif name == "AmbiguousDetail" and "next" in v:
                check_token(v["next"], 2)
        return one

    def struct(self, fields, v, name, form=1, root="result"):
        out = Decoder(self.doc, seen=self.seen).struct(fields, v, "", name, root)
        walk_fields(out, self.doc, fields, name, self.visit(form))
        return out

    def compact(self, obj):
        """The host writes the compact form: members in the order of the tables."""
        text = dump(obj)
        need(len(text.encode()) <= MESSAGE_LIMIT, "a message over 2 MiB")
        return text

    def ordered(self, t, v):
        """The members of every host-written struct follow the table's order."""
        m = TYPE.match(t)
        many, item, one = m.group(1), m.group(2), m.group(3)
        if many:
            for x in v:
                self.ordered(item, x)
        elif one in self.doc.types:
            kind, rows = self.doc.types[one]
            if kind == "struct":
                self.ordered_fields(rows, v)
            elif isinstance(v, Obj):
                self.ordered(dict((r[0], r[1]) for r in rows)[v[0][0]], v[0][1])

    def ordered_fields(self, rows, v):
        names = [n for n, _, _ in rows]
        have = [names.index(k) for k, _ in v]
        need(have == sorted(have), "members out of the table's order")
        types = {n: t for n, t, _ in rows}
        for k, x in v:
            self.ordered(types[k], x)

    def example(self, e):
        known = {"id", "class", "covers", "note", "store", "session", "before", "use", "limits", "send", "raw", "binary",
                 "size", "reply", "pushes", "close", "volatile", "pipe", "method", "http", "fill"}
        need(set(e) <= known and e.get("class") in ("host", "codec"), "its members: %s" % sorted(set(e) - known))
        self.covers |= set(e.get("covers", []))
        self.chain(e)
        if e["class"] == "host":
            need(e.get("store") in self.data["stores"], "its store")
        if "pipe" in e:
            self.pipe(e)
            return
        if "http" in e:
            need(e["http"]["status"] in (400, 503), "its HTTP status")
            self.covers.add("http:%d" % e["http"]["status"])
            return
        answer, id_, method, params = None, None, e.get("method"), None
        if "size" in e:
            answer = Answer(None, "MessageTooLarge", {"limit": MESSAGE_LIMIT}, True)
            need(e["size"] == MESSAGE_LIMIT + 1, "its size")
        elif "send" in e or "raw" in e:
            need(("send" in e) != ("raw" in e), "send or raw")
            send = copy.deepcopy(e.get("send"))
            for path, n in e.get("fill", {}).items():
                put(send, path, base64.b64encode(bytes(n)).decode())
            text = e["raw"] if "raw" in e else dump(node(send))
            try:
                id_, method, params = steps(self.doc, text, e.get("session") != "new", e.get("binary", False))
            except Answer as a:
                answer, id_ = a, a.id
        if method and params is not None:
            self.used.add(("call", method))
            walk_fields(params, self.doc, self.doc.params[method], method, self.visit(1))
            self.call(e, method, params)
        self.reply(e, answer, id_, method, params)
        for p in e.get("pushes", []):
            self.push(p)

    def key(self, e):
        """The session's key before this example."""
        bound = [b for b in e.get("before", []) if b.startswith("session.bind")]
        return self.by_id[bound[0]]["send"]["params"]["key"] if bound else self.keys[
            self.data["stores"][e["store"]]["host_key"]]

    def uploads(self, e):
        """The document's assembly rules over the calls before this one. Returns (code, detail) or a result."""
        kib, held, count, out = 262144, None, 0, None
        for x in [self.by_id[b] for b in e.get("before", [])] + [e]:
            call = copy.deepcopy(x["send"]) if "send" in x else {"method": ""}
            for path, n in x.get("fill", {}).items():
                put(call, path, base64.b64encode(bytes(n)).decode())
            kind, _, step = call["method"].partition(".")
            if kind not in ("write", "frontier"):
                continue
            p, write = call.get("params"), kind == "write"
            who = [kind] + [p.get(k) for k in ("creating_key", "request_id", "digest")]
            if step == "begin":
                total, heads = int(p["total_bytes"]), (int(p["total_bytes"]) - 4) // 32
                if write and p["creating_key"] != self.key(x):
                    out = "CreatingKeyMismatch", {"session_key": self.key(x)}
                elif write and total > 16777216:
                    out = "RequestTooLarge", {"limit": 16777216}
                elif not write and (total < 4 or (total - 4) % 32 or heads >> 32):
                    out = "InvalidParams", {"field": "total_bytes", "rule": "Value"}
                elif not write and heads > 524287:
                    out = "FrontierTooWide", {"limit": 524287}
                elif total < 1 or p["part_count"] != -(-total // kib):
                    out = "InvalidParams", {"field": "part_count" if total else "total_bytes", "rule": "Value"}
                elif held and (held["who"], held["total"]) != (who, total):
                    out = "AssemblyLimit", {"limit": "Connection"}
                else:
                    if not held:
                        count += 1
                        held = {"id": count, "who": who, "total": total, "n": p["part_count"], "parts": []}
                    out = {"upload_id": held["id"], "received": len(held["parts"])}
                continue
            if not held or held["who"][0] != kind or held["id"] != p["upload_id"]:
                out = "UnknownUpload", {}
                continue
            parts, broken = held["parts"], None
            if write and held["who"] != who:
                broken = "IdentityChanged"
            elif step == "part":
                data = b64(p["data"])
                if p["index"] > len(parts):
                    broken = "Gap"
                elif data is None:
                    broken = "InvalidBase64"
                elif len(data) > kib:
                    broken = "PartTooLarge"
                elif p["index"] == len(parts):
                    parts.append(data)
                elif parts[p["index"]] != data:
                    broken = "PartChanged"
                out = {"received": len(parts)}
            elif step == "abort":
                out, held = {}, None
            else:
                raw, held = b"".join(parts), None
                whole = len(parts) == -(-len(raw) // kib) and all(len(d) == kib for d in parts[:-1])
                out = raw
                if x["send"]["params"]["upload_id"] and not (whole and len(raw) == self.total(x, e)):
                    broken = "Incomplete"
                elif not write:
                    out = self.frontier(raw, self.begun(x)["digest"])
            if broken:
                out, held = ("AssemblyBroken:" + broken, {}), None
        return out

    def begun(self, x):
        return [self.by_id[b] for b in x["before"] if self.by_id[b]["send"]["method"].endswith(".begin")][-1]["send"]["params"]

    def total(self, x, _):
        return int(self.begun(x)["total_bytes"])

    @staticmethod
    def frontier(raw, digest):
        heads = [raw[i:i + 32] for i in range(4, len(raw), 32)]
        if hashlib.sha256(raw).hexdigest() != digest:
            return "DigestMismatch", {"computed": hashlib.sha256(raw).hexdigest()}
        if int.from_bytes(raw[:4], "big") != len(heads):
            return "InvalidParams", {"field": "heads", "rule": "Mismatch"}
        for i in range(1, len(heads)):
            if heads[i - 1] >= heads[i]:
                return "InvalidParams", {"field": "heads[%d]" % i, "rule": "Order"}
        return heads

    def assembly(self, e, method, p):
        want, reply = self.uploads(e), e.get("reply") or {}
        if isinstance(want, bytes):
            raw = want
            try:
                _, fields = decode_request(raw)
                if request_digest(raw) != p["digest"]:
                    raise Fault(None, None, "DigestMismatch", {"computed": request_digest(raw)})
                got = reply.get("result", {}).get("outcome", {})
                need("receipt" not in got or got["receipt"]["repo"] == fields["repo"], "its repository")
                return
            except Fault as f:
                want = f.code, f.detail
        if isinstance(want, list):
            need(reply.get("result", {}).get("version", {}).get("heads") == [x.hex() for x in want], "its heads")
        elif isinstance(want, tuple):
            err = reply.get("error", {}).get("data")
            need(err == {"code": want[0], "detail": want[1]}, "the assembly rules give %s %s" % want)
        else:
            need(reply.get("result") == want, "the assembly rules give %s" % want)

    def chain(self, e):
        """The examples before it are one session on one store, complete and in order."""
        before, done, calls = e.get("before", []), [], set()
        for b in before:
            x = self.by_id.get(b)
            need(x and x["class"] == "host" == e["class"], "before: %s" % b)
            need(x["store"] == e["store"], "before: %s has another store" % b)
            need(all(i in done for i in x.get("before", [])), "before: %s lacks its own" % b)
            need(x.get("limits", {}).items() <= e.get("limits", {}).items(), "before: %s has other limits" % b)
            need("close" not in x, "before: %s closes the connection" % b)
            done.append(b)
            calls.add((x.get("send") or {}).get("id") or parse_json(x["raw"]).get("id")[0])
        need(len(calls) == len(before) and (e.get("send") or {}).get("id") not in calls, "a call ID twice")
        for path, source in e.get("use", {}).items():
            name, _, there = source.partition("#")
            need(name in before and e["send"] is not None, "use of %s" % source)
            need(get(e["send"], path) == get(self.by_id[name], there), "use of %s: another value" % source)
            need(there.split(".", 1)[1] in self.by_id[name]["volatile"] or there in self.by_id[name]["volatile"],
                 "use of %s: it is not volatile" % source)
        for path in e.get("volatile", []):
            get(e if path.startswith("pushes") else e["reply"], path)

    def call(self, e, method, p):
        host = e["class"] == "host"
        if host and method.startswith(("write.", "frontier.")) and method != "frontier.heads":
            self.assembly(e, method, p)
        elif host and "creating_key" in p:
            need((p["creating_key"] != self.key(e)) == (self.error_code(e) == "CreatingKeyMismatch"), "its creating key")
        if host and method == "session.bind" and "result" in (e.get("reply") or {}):
            challenge = b64(e["limits"]["challenge"]).hex()
            repo = self.by_id["hello"]["reply"]["result"]["repo"]
            need("000101" + repo + challenge + p["key"] == self.proof["message"]
                 and b64(p["signature"]).hex() == self.proof["signature"], "its proof is not S2's vector S1")
        if "digest" in p and "creating_key" in p and not method.startswith("write."):
            same = request_digest(request_bytes(method, p)) == p["digest"]
            need(same != (self.error_code(e) == "DigestMismatch"), "its digest")
        for k in ("cursor", "applied_cursor", "page"):
            if k in p and isinstance(p[k], str) and self.error_rule(e) != "Token":
                kind = 1 if "cursor" in k else 3 if method == "branch.alias.list" else 2
                raw = check_token(p[k], kind)
                if kind == 2:
                    need(raw[:32] == self.query(method, p), "its token is for another query")

    def query(self, method, p):
        rows = [(n, t, o) for n, t, o in self.doc.params[method] if n not in ("at", "page")]
        kept = {n: p[n] for n, _, _ in rows if n in p and p[n] != {}}
        body = Obj([(Str(n), self.back(t, kept[n])) for n, t, _ in rows if n in kept])
        msg = Obj([(Str("method"), Str(method)), (Str("params"), body)])
        return hashlib.sha256(dump(msg).encode()).digest()

    def back(self, t, v):
        """A decoded value as JSON again, its members in the table's order."""
        m = TYPE.match(t)
        many, item, one = m.group(1), m.group(2), m.group(3)
        if many:
            return [self.back(item, x) for x in v]
        if one in self.doc.types:
            kind, rows = self.doc.types[one]
            if kind == "struct":
                return Obj([(Str(n), self.back(ty, v[n])) for n, ty, _ in rows if n in v])
            if isinstance(v, str):
                return Str(v)
            (name, x), = v.items()
            return Obj([(Str(name), self.back(dict((r[0], r[1]) for r in rows)[name], x))])
        return v if isinstance(v, bool) else Num(v) if isinstance(v, int) else Str(v)

    @staticmethod
    def error_code(e):
        return ((e.get("reply") or {}).get("error") or {}).get("message")

    @classmethod
    def error_rule(cls, e):
        if cls.error_code(e) != "InvalidParams":
            return None
        return e["reply"]["error"]["data"]["detail"].get("rule")

    # The rules a method may still report after the params decoded (step 11).
    LATE = {"Token", "Mismatch", "NoSuchPage", "Value", "Order", "Length", "Utf8", "Trailing", "Hex", "ReservedNode",
            "InvalidName", "MessageTooLong", "Unsupported", "Variant"}
    FINISH = {"Order", "Length", "Utf8", "Trailing", "ReservedNode", "InvalidName", "MessageTooLong", "Unsupported",
              "Variant"}

    def reply(self, e, answer, id_, method, params):
        close, r = e.get("close"), e.get("reply")
        if close is not None:
            need(set(close) == {"code", "reason"}, "its close")
            if close["reason"]:
                need(self.closes.get(close["reason"]) == close["code"], "its close code")
                self.carried.add((close["reason"], "close"))
                need(r or "error" not in self.doc.errors[close["reason"]][0], "a close without its error")
            else:
                need(close["code"] == 1001, "a close without a reason")
        if answer is not None and answer.code is None:
            need(r is None and close is None, "a notification got an answer")
            return
        if answer is not None:
            need(bool(close) == answer.close and (not close or close["reason"] == answer.code),
                 "%s: its close" % answer.code)
            if answer.detail is None:
                need(r is None, "%s is answered" % answer.code)
                return
        if r is None:
            need(answer is None and ("send" not in e or close), "it has no reply")
            return
        got = node(r)
        text = self.compact(got)
        need([k for k, _ in got] == ["jsonrpc", "id", "error" if "error" in r else "result"], "the reply's envelope")
        need(r["jsonrpc"] == "2.0" and (r["id"] == id_ or ("send" not in e and "raw" not in e and "size" not in e)),
             "the reply's ID")
        if "error" in r:
            self.error(e, got.get("error")[0], answer, method)
            return
        need(answer is None, "%s was expected" % (answer and answer.code))
        need(method in self.doc.results, "a result without its method")
        fields = self.doc.results[method]
        form = 2 if method == "entry.submit" or "entry" in e.get("covers", []) else 1
        out = self.struct(fields, got.get("result")[0], self.doc.shared.get(method, method), form)
        self.ordered_fields(fields, got.get("result")[0])
        self.used.add(("result", method))
        self.result(e, method, params, out, text)

    def result(self, e, method, p, out, text):
        if p is None:
            return
        if out.get("outcome") and "receipt" in out["outcome"]:
            r = out["outcome"]["receipt"]
            for k in ("creating_key", "request_id", "digest", "repo"):
                need(k not in p or p[k] == r[k], "the receipt's %s" % k)
            alias = method.startswith("branch.alias.")
            if method in WRITES and method not in ("entry.submit", "write.begin"):
                need(("next_base" in out) == (r["state"] == "committed" and not alias), "its next_base")
        else:
            need("next_base" not in out, "a next_base without a receipt")
        if "next" in out:
            raw = check_token(out["next"], 3 if method == "branch.alias.list" else 2)
            if method != "branch.alias.list":
                need(raw[:32] == self.query(method, p), "next is for another query")
                need(raw[32:64].hex() == out["version"]["fingerprint"], "next is for another version")
        if method == "view.inclusion":
            need(len(out["answers"]) == len(p["ops"]), "one answer for each op")
        if method in ("view.get", "view.checkout") and "page" not in p and "next" not in out:
            scope, parts = p["scope"], out["parts"]
            docs = [x["doc"]["doc"] for x in parts if "doc" in x]
            need(docs == sorted(docs), "documents out of order")
            if scope == "tree":
                need(not docs, "a document in the tree's scope")
            elif scope != "repository":
                want = [scope["doc"]] if "doc" in scope else scope["docs"]
                need(sorted(set(docs)) == want and not any("tree" in x for x in parts), "the scope's documents")
        if method == "stream.open":
            need(out["window_bytes"] <= p["window_bytes"], "a wider window than asked")

    def error(self, e, err, answer, method):
        need([k for k, _ in err] == ["code", "message", "data"], "the error's members")
        data = err.get("data")[0]
        need([k for k, _ in data] == ["code", "detail"], "the error's data")
        code = data.get("code")[0]
        need(code == err.get("message")[0] and code in self.doc.errors, "the error's code")
        ways, number, detail = self.doc.errors[code]
        need("error" in ways and str(err.get("code")[0]) == str(number), "%s: its number" % code)
        self.carried.add((code, "error"))
        d = data.get("detail")[0]
        need(detail, "%s: its detail" % code)
        fields = self.doc.types[detail][1]
        out = self.struct(fields, d, detail, root="detail")
        self.ordered_fields(fields, d)
        need(("close" in ways) == bool(e.get("close")), "%s: its close" % code)
        if code == "InvalidParams":
            self.rules.add(out["rule"])
        if answer is not None:
            need(code == answer.code and out == answer.detail,
                 "expected %s %s, the example says %s" % (answer.code, answer.detail, out))
            return
        early = {"ParseError", "HelloRequired"} | ({"InvalidRequest", "MethodNotFound", "SplicesOutOfOrder",
                 "AliasReserved"} if method != "write.finish" else set())
        need(method is None or code not in early, "%s, but the message passes steps 1 to 10" % code)
        if code == "InvalidParams" and method is not None:
            need(out["rule"] in self.LATE, "%s cannot come after the params" % out["rule"])
            names = {n for n, _, _ in self.doc.params[method]}
            finish = method in ("write.finish", "frontier.finish")
            need(re.split(r"[.\[]", out["field"])[0] in (names if not finish else {"request", "heads"}), "its field")
            need(finish or out["rule"] not in self.FINISH, "%s cannot come after the params" % out["rule"])

    def push(self, p):
        got = node(p)
        self.compact(got)
        need([k for k, _ in got] == ["jsonrpc", "method", "params"] and p["jsonrpc"] == "2.0", "a push's envelope")
        name = p["method"]
        need(name in self.doc.pushes, "the push %s" % name)
        fields = self.doc.pushes[name]
        params = got.get("params")[0]
        if name == "stream.reset":
            code = p["params"]["code"]
            need(code in self.doc.errors and "reset" in self.doc.errors[code][0], "a reset with %s" % code)
            self.carried.add((code, "reset"))
            need(bool(p["params"]["detail"]) == (code == "SnapshotTooLarge"), "a reset's detail")
        out = self.struct(fields, params, name, root="params")
        self.ordered_fields(fields, params)
        self.used.add(("push", name))
        if name == "stream.part" and "text" in out["content"]:
            need(out["content"]["text"], "an empty part")

    def pipe(self, e):
        got = node(e["pipe"])
        out = self.typed("PipeLine", got, "line")
        self.ordered("PipeLine", got)
        if "failed" in out["event"] and isinstance(out["event"], dict):
            f = out["event"]["failed"]
            need(f["code"] in self.doc.start, "the start code %s" % f["code"])
            want = set(self.doc.start[f["code"]])
            if f["code"] == "EndpointRefused" and f["detail"]["reason"] != "TooLong":
                want.discard("length")
                want.discard("TooLong")
            want.discard("TooLong")
            need(set(f["detail"]) == want, "its detail: %s" % sorted(want))
            self.carried.add((f["code"], "pipe"))

    def coverage(self):
        d = self.doc
        miss = [("call", m) for m in d.params if ("call", m) not in self.used]
        miss += [("result", m) for m in d.results if ("result", m) not in self.used]
        miss += [("push", m) for m in d.pushes if ("push", m) not in self.used]
        miss += [(c, w) for c, (ways, _, _) in d.errors.items() for w in ways if (c, w) not in self.carried]
        miss += [(c, "pipe") for c in d.start if (c, "pipe") not in self.carried]
        miss += [("receipt", c) for c in self.codes if c not in self.receipt_codes]
        miss += [("rule", r) for r, _, _ in d.types["ParamRule"][1] if r not in self.rules]
        miss += [("S2 §4.2", r) for r in REFUSALS + EQUALS if r not in self.covers]
        miss += [("http", s) for s in (400, 503) if "http:%d" % s not in self.covers]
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
        types(d.types["PipeLine"][1], reach)
        for fields in d.params.values():
            types(fields, params)
        miss = []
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
        need(not miss, "forms the host can write, with no example: %s" % miss)
        used = reach | params | set(d.shared.values()) | {"Empty", "Command", "PipeLine"}
        need(set(d.types) <= used, "types nothing uses: %s" % sorted(set(d.types) - used))

    # -------------------------------------------------------------- the sizes
    def widest(self):
        d = self.doc
        call = "c" * 128
        u8m, u16m, u32m, u64m = 255, 65535, 4294967295, str(2 ** 64 - 1)
        h32, h16 = "f" * 64, "f" * 32
        token = lambda raw: base64.b64encode(bytes(raw)).decode()
        cursor = token(2 + 201 + 16)
        page = lambda position: token(2 + 65 + position + 16)
        heads = [("%064x" % i) for i in range(64)]
        version = {"count": 64, "fingerprint": h32, "frontier_ref": h16, "heads": heads}
        ref = {"frontier_ref": h16}
        msg = lambda m, p: width(node({"jsonrpc": "2.0", "id": call, "method": m, "params": p}))
        push = lambda m, p: width(node({"jsonrpc": "2.0", "method": m, "params": p}))
        res = lambda r: width(node({"jsonrpc": "2.0", "id": call, "result": r}))

        def checked(m, p, exact=True):
            text = dump(node({"jsonrpc": "2.0", "id": call, "method": m, "params": p}))
            _, _, got = steps(d, text, True)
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
        out["anchor_list"] = checked("anchor.list", {"branch": h16, "at": ref, "name": "\0" * 255, "page": page(40)})
        out["identity_grants"] = checked("identity.grants", {"at": ref, "grantee": h32, "page": page(45)})
        out["alias_list"] = checked("branch.alias.list", {"page": token(2 + 40 + 16)})
        out["request_detail"] = checked("request.detail", {"request_id": h16, "digest": h32, "fingerprint": h32,
                                                           "section": 2, "page": u32m})
        out["request_missing"] = checked("request.missing", {"request_id": h16, "digest": h32, "judgment": h16,
                                                             "page": u32m})
        out["frontier_heads"] = checked("frontier.heads", {"frontier_ref": h16, "page": u32m})
        out["docs"] = width(node(["0" * 64] * 30000))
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
        shortest = width(node({"jsonrpc": "2.0", "id": "c", "method": "view.inclusion", "params": {
            "branch": h16, "at": "tip", "ops": []}}))
        ops = (MESSAGE_LIMIT - shortest + 1) // 67
        out["inclusion"] = res({"version": version, "answers": []}) + ops * (
            width(node({"state": "committed_after", "visible": False})) + 1) - 1
        row = {"id": h32, "name": "\0" * 255, "message": "\0" * 16384, "frontier": version}
        self.fields_of("AnchorRow", row)
        out["anchor_row"] = res({"version": version, "anchors": [row], "next": page(40)})
        grant = {"grantee": h32, "authors": [], "main": False, "proposals": {"list": []}, "caps": u16m,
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
        detail = {"branch": h16, "version": version, "parent": h32, "component": u32m, "name": "\0" * 255,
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


def read(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def load():
    return [read(DOC), read(S2), read(CODE_RS)] + [json.loads(read(p)) for p in (EXAMPLES, S2_VECTORS, B5_VECTORS)]


def run(inputs):
    global WRITES
    r = Run(*inputs)
    WRITES = {m for m, f in r.doc.params.items() if f and f[0][0] == "creating_key" and not m.startswith("write.")}
    WRITES |= {"write.begin"}
    r.all()
    return r


# ------------------------------------------------------------------ negative controls
def controls(inputs):
    def text(which, old, new):
        def change(x):
            need(x[which].count(old) >= 1, "the control's text is gone: %s" % old)
            x[which] = x[which].replace(old, new, 1)
        return change

    def ex(name, *path, value=None, drop=False, f=None):
        def change(x):
            v = [e for e in x[3]["examples"] if e["id"] == name][0]
            for k in path[:-1]:
                v = v[k]
            if drop:
                del v[path[-1]]
            else:
                v[path[-1]] = f(v[path[-1]]) if f else value
        return change

    def without(name):
        def change(x):
            n = len(x[3]["examples"])
            x[3]["examples"] = [e for e in x[3]["examples"] if e["id"] != name]
            need(len(x[3]["examples"]) == n - 1, "the control's example is gone: %s" % name)
        return change

    def both(*changes):
        def change(x):
            for c in changes:
                c(x)
        return change

    def calm(name):
        """Drop the example's volatile list, so that only the rule under test can find the damage."""
        return ex(name, "volatile", drop=True)

    flip = lambda h: ("0" if h[0] != "0" else "1") + h[1:]
    receipt = ("reply", "result", "outcome", "receipt")
    detail = ("reply", "error", "data", "detail")
    later = "| `offset` | `u32` | |\n| `len` | `u32` | |\n| `author` | `ActorId` | |\n| `text`"
    # name: (what the report must say, the damage)
    cases = {
        "the document: a field renamed": (
            "'outcome.receipt', 'rule': 'Unknown'", text(0, "| `detail_tag` | `u16`", "| `detail_tagg` | `u16`")),
        "the document: a field's type changed": (
            "'outcome.receipt.op_count', 'rule': 'Type'", text(0, "| `op_count` | `u64`", "| `op_count` | `u32`")),
        "the document: a field added": ("insert.x', 'rule': 'Missing'", text(0, later, "| `x` | `u32` | |\n" + later)),
        "the document: a method renamed": (
            "methods: ['repo.state', 'repo.status']", text(0, "### Method `repo.status`", "### Method `repo.state`")),
        "the document: an undefined type": (
            "an undefined type: Versoin", text(0, "| `version` | `Version` | `F₀` |", "| `version` | `Versoin` | `F₀` |")),
        "the document: a type nothing uses": (
            "types nothing uses: ['Spare']", text(0, "### Type `Empty`\n", "### Type `Spare`\n\n| Field | Type | Meaning |\n"
                                                  "|---|---|---|\n| `x` | `u8` | |\n\n### Type `Empty`\n")),
        "the document: a code renamed": (
            "codes: ['InvalidAck', 'InvalidAk']", text(0, "| `InvalidAck` | error |", "| `InvalidAk` | error |")),
        "the document: a wrong number": (
            "ParseError: its number", text(0, "| `ParseError` | error | -32700 |", "| `ParseError` | error | -32000 |")),
        "the document: a bound too small": (
            "868 is over 512", text(0, "| A continuation of `tree.list` | 4,096 |", "| A continuation of `tree.list` | 512 |")),
        "the document: a wrong widest case": ("the table says 867", text(0, "| 4,096 | 868 |", "| 4,096 | 867 |")),
        "the document: a close that leaves the connection open": ("BadSessionProof: a close leaves it open", text(
            0, "| `BadSessionProof` | error, close | -32000 | `Empty` | `session.bind` | closed | gone |",
            "| `BadSessionProof` | error, close | -32000 | `Empty` | `session.bind` | same | gone |")),
        "the document: a ragged table": ("a table with uneven rows", text(0, "| `tip` | — |", "| `tip` | — | — |")),
        "S2: a new method": ("methods: ['tree.walk']", text(1, "`tree.list(branch", "`tree.walk(branch, at)`, `tree.list(branch")),
        "S2: a new code": ("codes: ['HelloTwice']", text(1, "| `HelloRequired` | §3 |", "| `HelloRequired`, `HelloTwice` | §3 |")),
        "code.rs: a new recorded code": ("('receipt', 'Other')", text(
            2, 'UnknownBase => "UnknownBase",', 'UnknownBase => "UnknownBase",\n        Other => "Other",')),
        "an example dropped: a refusal": ("('S2 §4.2', 'base64 pad bits')", without("strict.base64-pad-bits")),
        "an example dropped: a method": ("('call', 'stream.close')", both(
            without("stream.close"), without("stream.resume"), without("stream.resume.scope"), without("stream.resume.state"))),
        "an example dropped: a reset": ("('SnapshotTooLarge', 'reset')", without("stream.reset.snapshot")),
        "an example dropped: an optional member": ("AliasRow", text(0, "| `name` | `Text` | Sliced |", "| `name?` | `Text` | Sliced |")),
        "an example dropped from a chain": ("before: write.abort", without("write.abort")),
        "two examples of a chain with one ID": ("a call ID twice", both(
            ex("write.part", "send", "id", value="c1"), ex("write.part", "reply", "id", value="c1"))),
        "a command's digest": ("doc.edit: its digest", ex("doc.edit", "send", "params", "digest", f=flip)),
        "a command's text": ("doc.edit: its digest", ex("doc.edit", "send", "params", "input", "splices", 0, "text", value="x")),
        "a command's creating key": ("doc.create: its creating key", both(
            ex("doc.create", "send", "params", "creating_key", f=flip), ex("doc.create", *receipt, "creating_key", f=flip))),
        "a receipt's fingerprint": ("doc.edit: a receipt's fingerprint", ex("doc.edit", *receipt, "fingerprint", f=flip)),
        "a receipt's op": ("doc.edit: a receipt's fingerprint", ex("doc.edit", *receipt, "ops", 0, "op", f=flip)),
        "a receipt's code": ("receipt.BadSignature: a receipt's fingerprint", ex(
            "receipt.BadSignature", *receipt, "state", "rejected", "code", value="Malformed{framing}")),
        "a receipt's unknown code": ("is no recorded code", ex(
            "receipt.BadSignature", *receipt, "state", "rejected", "code", value="RequestConflict")),
        "a receipt for another request": ("the receipt's request_id", ex("doc.edit", *receipt, "request_id", f=flip)),
        "a version's fingerprint": ("a version's fingerprint", ex("tree.list", "reply", "result", "version", "fingerprint", f=flip)),
        "a version's heads left out": ("a version's heads", ex("tree.list", "reply", "result", "version", "heads", drop=True)),
        "a missing next_base": ("doc.edit: its next_base", both(
            calm("doc.edit"), ex("doc.edit", "reply", "result", "next_base", drop=True))),
        "a next_base on an alias write": ("branch.alias.put: its next_base", ex(
            "branch.alias.put", "reply", "result", "next_base", value={"unavailable": {"count": 1}})),
        "an unknown member in a result": ("'rule': 'Unknown'", ex("tree.list", "reply", "result", "total", value=2)),
        "a null in a result": ("'field': 'next', 'rule': 'Null'", ex("tree.list", "reply", "result", "next", value=None)),
        "a run that is too short": ("runs that do not cover", ex(
            "view.get.doc", "reply", "result", "parts", 0, "doc", "runs", 0, "len", value=1)),
        "a page token for another query": ("next is for another query", ex("tree.list.page-1", "send", "params", "parent", f=flip)),
        "a page token for another version": ("next is for another version", both(
            ex("tree.list.page-1", "reply", "result", "version", "heads", value=["11" * 32]),
            ex("tree.list.page-1", "reply", "result", "version", "fingerprint",
               value=hashlib.sha256(ids(["11" * 32])).hexdigest()))),
        "a damaged page token": ("a token's checksum", ex("tree.list.page-1", "reply", "result", "next", f=lambda t: "B" + t[1:])),
        "a page token in a cursor's place": ("a token's version or kind", both(
            calm("stream.open.doc"), lambda x: ex("stream.open.doc", "pushes", 2, "params", "cursor", value=[
                e for e in x[3]["examples"] if e["id"] == "tree.list.page-1"][0]["reply"]["result"]["next"])(x))),
        "a wrong refusal": ("strict.null: expected InvalidParams", ex("strict.null", *detail, "rule", value="Type")),
        "a wrong field": ("strict.null: expected InvalidParams", ex("strict.null", *detail, "field", value="at")),
        "a refusal of a legal call": ("Surrogate cannot come after the params", both(
            calm("equal.surrogate-pair"), ex("equal.surrogate-pair", "reply", value={
                "jsonrpc": "2.0", "id": "c1", "error": {"code": -32602, "message": "InvalidParams", "data": {
                    "code": "InvalidParams", "detail": {"field": "input", "rule": "Surrogate"}}}}))),
        "a legal answer to a bad call": ("strict.null: InvalidParams was expected", lambda x: ex(
            "strict.null", "reply", value=[e for e in x[3]["examples"] if e["id"] == "doc.edit"][0]["reply"])(x)),
        "an answer to a notification": ("a notification got an answer", ex("envelope.notification", "reply", value={
            "jsonrpc": "2.0", "id": None, "error": {"code": -32600, "message": "InvalidRequest", "data": {
                "code": "InvalidRequest", "detail": {"reason": "Method"}}}})),
        "another ID in the reply": ("doc.edit: the reply's ID", ex("doc.edit", "reply", "id", value="c9")),
        "a close without its error": ("a close without its error", ex("session.bind.bad-proof", "reply", drop=True)),
        "an error without its close": ("BadSessionProof: its close", ex("session.bind.bad-proof", "close", drop=True)),
        "a wrong close code": ("envelope.call-id: its close code", ex("envelope.call-id", "close", "code", value=1011)),
        "members out of order": ("out of the table's order", ex(
            "view.inclusion", "reply", "result", f=lambda r: dict(reversed(list(r.items()))))),
        "a session proof": ("not S2's vector S1", ex("session.bind", "limits", "challenge", f=lambda c: "A" + c[1:])),
        "an assembly that forgives a gap": ("give AssemblyBroken:Gap", ex("write.part.gap", "reply", value={
            "jsonrpc": "2.0", "id": "c2", "result": {"received": 0}})),
        "an assembly with a wrong progress": ("the assembly rules give", ex("write.begin.again", "reply", "result", "received", value=0)),
        "assembled bytes with another fault": ("'rule': 'Trailing'", ex("bytes.trailing", *detail, "rule", value="Length")),
        "a start code without its detail": ("its detail: ['found']", ex(
            "pipe.SchemaUnsupported", "pipe", "event", "failed", "detail", value={})),
    }
    failed = 0
    for name, (says, change) in cases.items():
        x = copy.deepcopy(inputs)
        change(x)
        try:
            run(x)
            report = None
        except Bad as b:
            report = str(b)
        ok = report is not None and says in report
        failed += not ok
        print("%-7s %s%s" % ("found" if ok else "MISSED", name, "" if ok else ": " + str(report)[:300]))
    need(not failed, "%d controls were missed" % failed)
    print("%d controls, each found by its own rule" % len(cases))


def main():
    inputs = load()
    if sys.argv[1:] == ["--sizes"]:
        for k, n in Run(*inputs).widest().items():
            print("%-18s %s" % (k, "{:,}".format(n)))
        return
    need(sys.argv[1:] in ([], ["--controls"]), "usage: check.py [--sizes | --controls]")
    r = run(inputs)
    print("%d methods, %d error codes, %d recorded codes, %d examples: ok" % (
        len(r.doc.params), len(r.doc.errors), len(r.codes), len(inputs[3]["examples"])))
    if sys.argv[1:]:
        controls(inputs)


if __name__ == "__main__":
    try:
        main()
    except Bad as b:
        sys.exit("check.py: %s" % b)
