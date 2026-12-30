"""The P6 wire document as a schema: its tables, the strict JSON of S2 §4.2, the params decoder, the
order of checks, and the request's bytes (S2 §1.4).

Standard library only. Written from the specs; it shares no code with gen.py. check.py uses it.
"""

import base64
import hashlib
import json
import re
import struct

MESSAGE_LIMIT = 2 * 1024 * 1024
COMPONENTS_LIMIT = 2_093_056
NESTING_LIMIT = 127
CALL_ID = re.compile(r"[A-Za-z0-9._:-]{1,128}\Z")
ZERO32, ONES32 = "00" * 32, "ff" * 32

# Every domain tag of the repository: B5's five, S2's four, P6's two.
TAGS = [b"deve-notebook." + t + b"\0" for t in (
    b"repo-id", b"op-id", b"op-sig", b"enrol-digest", b"enrol-sig", b"request-digest", b"local-session",
    b"receipt", b"delivery", b"endpoint", b"token")]
OP_ID, OP_SIG, REQUEST, SESSION, RECEIPT, DELIVERY, TOKEN = (TAGS[i] for i in (1, 2, 5, 6, 7, 8, 10))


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
    """A string. `lone`: it holds a lone surrogate, kept as that code unit. `escaped`: it was spelled with \\u."""
    lone = escaped = False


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
        units, lone, escaped = [], False, False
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
            escaped = True
            i += 6
            if 0xD800 <= c < 0xDC00 and re.match(r"\\u[dD][c-fC-F][0-9a-fA-F]{2}", text[i:i + 6]):
                c = 0x10000 + ((c - 0xD800) << 10) + int(text[i + 2:i + 6], 16) - 0xDC00
                i += 6
            elif 0xD800 <= c < 0xE000:
                lone = True
            units.append(chr(c))
        s = Str("".join(units))
        s.lone, s.escaped = lone, escaped
        return s

    def value(depth):
        nonlocal i
        space()
        if i >= len(text):
            raise Syntax("end")
        c = text[i]
        if c == '"':
            return string()
        if c in "{[" and depth > NESTING_LIMIT:
            raise Syntax("depth")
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

    v = value(1)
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
HEX16 = {"BranchId", "IntentId", "RequestId", "Judgment", "FrontierRef", "Nonce"}
PLAIN_TYPES = {"bool", "u8", "u16", "u32", "u64", "Text", "Bytes", "Bytes32", "Signature", "Token", "PartData"}
TYPE = re.compile(r"(?:(list|set)<(\w+)>|(\w+))(?:\[(\d+)\.\.(\d*)\])?\Z")


class Doc:
    def __init__(self, text):
        self.types, self.params, self.results, self.pushes = {}, {}, {}, {}
        self.errors, self.sizes, self.start = {}, [], {}
        self.after = {}  # a code's connection and assembly after it
        self.rows = {}   # the other tables, by their header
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
                self.after[c.group(1)] = (connection, assembly)
        elif head == ["Case", "Bound", "Constructed"]:
            self.sizes = [(c, int(b.replace(",", "")), w) for c, b, w in rows]
        elif head == ["Start code", "Detail"]:
            for names, detail in rows:
                for n in re.findall(r"`(\w+)`", names):
                    self.start[n] = re.findall(r"`(\w+)`", detail)
        else:
            need(tuple(head) not in self.rows, "two tables with the header %s" % head)
            self.rows[tuple(head)] = rows


# ------------------------------------------------------------------ the params decoder
class Fault(Exception):
    """An InvalidParams error, or another refusal of one field with its own code. `why` names S2 §4.2's rule."""

    def __init__(self, field, rule, code="InvalidParams", detail=None, why=None):
        super().__init__(field, rule, code)
        self.code, self.why = code, why
        self.detail = detail if detail is not None else {"field": field, "rule": rule}


BASE64 = re.compile(r"(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?")


def b64(s):
    if not BASE64.fullmatch(s):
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
            raise Fault(at, "Null", why="null")
        if not isinstance(v, Obj):
            raise Fault(at, "Type", why="wrong type")
        nested = "nested " if path else ""
        out = {}
        for n, t, optional in fields:
            p = path + "." + n if path else n
            got = v.get(n)
            if self.seen is not None and optional:
                self.seen.add((where, n, bool(got)))
            if not got:
                if not optional:
                    raise Fault(p, "Missing", why="missing member")
                continue
            if len(got) > 1:
                escaped = any(k.escaped for k, _ in v if k == n)
                raise Fault(p, "Duplicate", why=nested + "duplicate member" + (" after unescaping" if escaped else ""))
            out[n] = self.value(t, got[0], p)
            self.bounds(where, n, out[n], p, got[0])
        if any(k not in [n for n, _, _ in fields] for k, _ in v):
            raise Fault(at, "Unknown", why=nested + "unknown member")
        return out

    def value(self, t, v, path):
        m = TYPE.match(t)
        many, item, one, low, high = m.groups()
        if v is None:
            raise Fault(path, "Null", why="null")
        if many:
            if not isinstance(v, list) or isinstance(v, Obj):
                raise Fault(path, "Type", why="wrong type")
            if low and not int(low) <= len(v) <= (int(high) if high else len(v)):
                raise Fault(path, "Length")
            out = [self.value(item, x, "%s[%d]" % (path, i)) for i, x in enumerate(v)]
            if many == "set":
                for i in range(1, len(out)):
                    if bytes.fromhex(out[i - 1]) >= bytes.fromhex(out[i]):
                        raise Fault("%s[%d]" % (path, i), "Order", why="set with a duplicate" if out[i - 1] == out[i]
                                    else "set out of order")
            return out
        if one == "bool":
            if v is not True and v is not False:
                raise Fault(path, "Type", why="a number as a boolean" if isinstance(v, Num) else "wrong type")
            return v
        if one in ("u8", "u16", "u32"):
            if not isinstance(v, Num):
                raise Fault(path, "Type", why="wrong type")
            return self.integer(v, int(one[1:]), path, "")
        if one in self.doc.types:
            kind, rows = self.doc.types[one]
            if kind == "struct":
                return self.struct(rows, v, path, one)
            if isinstance(v, str) and not isinstance(v, Num):
                if v.lone:
                    raise Fault(path, "Surrogate", why="lone surrogate")
                name, content = v, None
            elif isinstance(v, Obj) and len(v) == 1:
                name, content = v[0]
            else:
                raise Fault(path, "Type", why="wrong type")
            row = [r for r in rows if r[0] == name]
            if not row or (row[0][1] is None) != isinstance(v, str):
                raise Fault(path, "Variant", why="unknown variant" if not row else None)
            if self.seen is not None:
                self.seen.add((one, name))
            return name if row[0][1] is None else {name: self.value(row[0][1], content, path + "." + name)}
        if not isinstance(v, str) or isinstance(v, Num):
            raise Fault(path, "Type", why="u64 as a number" if one == "u64" and isinstance(v, Num) else "wrong type")
        if one == "PartData":
            return str(v)
        if v.lone:
            raise Fault(path, "Surrogate", why="lone surrogate")
        if one == "Text":
            if low and not int(low) <= len(v.encode()) <= (int(high) if high else 1 << 62):
                raise Fault(path, "Length")
        elif one == "u64":
            self.integer(v, 64, path, "u64 ")
        elif one in HEX32 or one in HEX16:
            n = 64 if one in HEX32 else 32
            if not re.match(r"[0-9a-f]{%d}\Z" % n, v):
                raise Fault(path, "Hex", why="upper-case hex" if re.match(r"[0-9a-fA-F]{%d}\Z" % n, v) else
                            "short hex" if len(v) < n else None)
        else:
            raw = b64(v)
            if raw is None:
                raise Fault(path, "Base64", why="base64 whitespace" if re.search(r"\s", v) else
                            "base64 alphabet" if re.search(r"[^A-Za-z0-9+/=]", v) else
                            "base64 pad bits" if BASE64.fullmatch(v) else "base64 padding")
            if len(raw) != {"Bytes32": 32, "Signature": 64}.get(one, len(raw)):
                raise Fault(path, "Base64", why="signature length" if one == "Signature" else None)
        return str(v)

    @staticmethod
    def integer(v, bits, path, of):
        """An unsigned integer by its text, of any length."""
        why = None
        if not re.match(r"(?:0|[1-9][0-9]*)\Z", v):
            why = ("exponent" if re.search("[eE]", v) else "fraction" if "." in v else "negative zero" if v == "-0" else
                   "negative integer" if v.startswith("-") else "u64 leading zero" if v.startswith("0") else "not a number")
        elif len(v) > 20 or int(v) >= 1 << bits:
            why = of + "out of range" if of else "integer out of range"
        if why:
            raise Fault(path, "Integer", why=why)
        return int(v)


TREE_NODE = {"tree.rename", "tree.move", "tree.delete", "tree.restore"}
TREE_NAME = {"doc.create", "dir.create", "tree.rename"}


def bounds(where, name, v, path, raw, window=MESSAGE_LIMIT, diff=False):
    """P5-0's field bounds and the others this document puts on one field."""
    if where == "hello" and name == "version" and v != 1:
        raise Fault(None, None, "IncompatibleClient", {"reason": {"version": {"supported": [1]}}})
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
            if diff:
                return
            raise Fault(path + ".whole", "Unsupported")
        end = 0
        for i, s in enumerate(v["splices"]):
            if s["pos"] < end:
                raise Fault(None, None, "SplicesOutOfOrder", {"index": i}, "splices out of order")
            end = s["pos"] + s["len"]
    if name == "section" and v not in (1, 2):
        raise Fault(path, "Value")
    if name == "components" and where == "tree.resolve" and width(raw) > COMPONENTS_LIMIT:
        raise Fault(path, "Length")
    if where in ("stream.open", "stream.resume"):
        if name == "scope" and v != "tree" and "doc" not in v:
            raise Fault(path, "Unsupported")
        if name == "window_bytes" and v < window:
            raise Fault(path, "Value")


# ------------------------------------------------------------------ the steps a message goes through
class Answer(Exception):
    """What the host answers before any state is read: an error, a close, or nothing."""

    def __init__(self, id_, code, detail, close=False, why=None):
        super().__init__(code)
        self.id, self.code, self.detail, self.close, self.why = id_, code, detail, close, why


def steps(doc, text, hello_done, binary=False, window=MESSAGE_LIMIT, marked=lambda method: None, seen=None, diff=False):
    """Steps 1 to 10. Returns (id, method, decoded params) or raises Answer. Step 9 calls `marked`."""
    if len(text.encode("utf-8", "surrogatepass")) > MESSAGE_LIMIT:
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
    marked(method)
    try:
        if not msg.get("params"):
            raise Fault("params", "Missing")
        decode = Decoder(doc, lambda *a: bounds(*a, window=window, diff=diff), seen)
        return id_, method, decode.struct(doc.params[method], msg.get("params")[0], "", method)
    except Fault as f:
        raise Answer(id_, f.code, f.detail, f.code == "IncompatibleClient", f.why)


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
        out += h(p["doc"]) + base() + bytes([p["merge"]])
        if "whole" in p["input"]:
            return out + b"\x02" + lp(p["input"]["whole"].encode())
        splices = p["input"]["splices"]
        out += b"\x01" + u32(len(splices))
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

    def count(self, least):
        """A count that the remaining bytes can hold, at `least` bytes an item."""
        n = self.num(4)
        if n * least > len(self.b) - self.i:
            raise Fault("request", "Length")
        return n

    def set(self):
        out = [self.hex(32) for _ in range(self.count(32))]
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
        p["frames"] = [base64.b64encode(r.take(r.num(4))).decode() for _ in range(r.count(4))]
        if not p["frames"]:
            raise Fault("request", "Length")
        method = "entry.submit"
    else:
        method = r.text()
        p["method_version"] = r.num(2)
        if p["method_version"] != 1:
            raise Fault("request.method_version", "Value")
        p["author"] = r.hex(32)
        if method not in ORDER:
            raise Fault(None, None, "MethodNotFound", {})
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
                    p[f] = {"splices": [{"pos": r.num(4), "len": r.num(4), "text": r.text()} for _ in range(r.count(12))]}
            elif f == "targets":
                p[f] = r.set()
            elif f in ("name", "message"):
                p[f] = r.text()
            else:
                p[f] = r.hex(16 if f in ("expected", "to", "intent", "target_intent") else 32)
    if r.i != len(b):
        raise Fault("request", "Trailing")
    for f in p:
        bounds(method, f, p[f], "request." + f, None)
    return method, p


def request_digest(b):
    return hashlib.sha256(REQUEST + b).hexdigest()
