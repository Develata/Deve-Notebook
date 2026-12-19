"""Damages the wire document, its sources and the examples, and expects check.py to find each damage.

`controls` holds the damages written by hand, each with the words its report must contain. A report of a
malformed value or of a crash does not count. Those named "r1" are the first review's, which the first
checker let pass.

`sweep` changes every value of every example, and every row of the document's tables. What nothing finds
must match ACCEPTED, with a reason. It also counts the changes that only made the checker stumble.
"""

import base64
import copy
import multiprocessing
import re

import check
import host
from wire import Bad, Fault, Syntax, need, u32, u64

DOC, S2, CODE, DATA = 0, 1, 2, 3


# ------------------------------------------------------------------ the damages
def text(which, old, new):
    def change(x):
        need(x[which].count(old) >= 1, "the control's text is gone: %s" % old)
        x[which] = x[which].replace(old, new, 1)

    return change


def find(x, name):
    found = [e for e in x[DATA]["examples"] if e["id"] == name]
    need(len(found) == 1, "the control's example is gone: %s" % name)
    return found[0]


def ex(name, path, value=None, f=None, drop=False, add=False):
    """Changes one value of an example."""

    def change(x):
        v = find(x, name)
        steps = check.steps_of(path)
        for k in steps[:-1]:
            v = v[k]
        need(
            add or (steps[-1] in v if isinstance(v, dict) else steps[-1] < len(v)),
            "the control's value is gone: %s %s" % (name, path),
        )
        if drop:
            del v[steps[-1]]
        else:
            v[steps[-1]] = f(v[steps[-1]]) if f else copy.deepcopy(value)

    return change


def copied(name, path, source, at):
    """Puts another example's value in the place of one."""
    return lambda x: ex(name, path, value=check.get(find(x, source), at))(x)


def both(*changes):
    def change(x):
        for c in changes:
            c(x)

    return change


def without(name):
    def change(x):
        x[DATA]["examples"].remove(find(x, name))

    return change


def error(code, number=-32000, id_="c1", **detail):
    return {
        "jsonrpc": "2.0",
        "id": id_,
        "error": {"code": number, "message": code, "data": {"code": code, "detail": detail}},
    }


def flip(v):
    return ("0" if v[0] != "0" else "1") + v[1:]


def resealed(f):
    """Changes a token's fields, and gives it the checksum of what it then holds."""

    def change(t):
        raw = base64.b64decode(t)
        return host.token(raw[1], f(raw[2:-16]))

    return change


def receipted(name, path, form, f):
    """Changes a receipt, and gives it the fingerprint of what it then says."""

    def change(x):
        r = check.get(find(x, name), path)
        f(r)
        r["fingerprint"] = host.receipt_fingerprint(r, form)

    return change


def redetail(f):
    def change(r):
        raw = f(base64.b64decode(r["detail"]))
        r["detail"], r["detail_bytes"] = base64.b64encode(raw).decode(), str(len(raw))

    return change


REFUSED = "reply: the members ['jsonrpc', 'id', 'result'], the model has ['jsonrpc', 'id', 'error']"
ANSWERED = "reply: the members ['jsonrpc', 'id', 'error'], the model has ['jsonrpc', 'id', 'result']"
RECEIPT, DETAIL = "reply.result.outcome.receipt", "reply.error.data.detail"


def cases():
    later = "| `offset` | `u32` | |\n| `len` | `u32` | |\n| `author` | `ActorId` | |\n| `text`"
    r1, out = "r1 ", {}
    doc = out.update
    doc(
        {
            "the document: a field renamed": (
                "op_counts', 'rule': 'Missing'",
                text(DOC, "| `op_count` | `u64`", "| `op_counts` | `u64`"),
            ),
            "the document: a field's type changed": (
                "op_count', 'rule': 'Type'",
                text(DOC, "| `op_count` | `u64`", "| `op_count` | `u32`"),
            ),
            "the document: a field added": (
                "insert.x', 'rule': 'Missing'",
                text(DOC, later, "| `x` | `u32` | |\n" + later),
            ),
            "the document: a method renamed": (
                "methods: ['repo.state', 'repo.status']",
                text(DOC, "### Method `repo.status`", "### Method `repo.state`"),
            ),
            "the document: an undefined type": (
                "an undefined type: Versoin",
                text(DOC, "| `version` | `Version` | `F₀` |", "| `version` | `Versoin` | `F₀` |"),
            ),
            "the document: a type nothing uses": (
                "types nothing uses: ['Spare']",
                text(
                    DOC,
                    "### Type `Empty`\n",
                    "### Type `Spare`\n\n| Field | Type | Meaning |\n|---|---|---|\n| `x` | `u32` | |\n\n### Type `Empty`\n",
                ),
            ),
            "the document: a code renamed": (
                "codes: ['InvalidAck', 'InvalidAk']",
                text(DOC, "| `InvalidAck` | error |", "| `InvalidAk` | error |"),
            ),
            "the document: a wrong number": (
                "ParseError: its number",
                text(DOC, "| `ParseError` | error | -32700 |", "| `ParseError` | error | -32000 |"),
            ),
            "the document: a bound too small": (
                "1290 is over 1148",
                text(
                    DOC,
                    "| One fragment of `identity.grants` without its slices | 4,096 |",
                    "| One fragment of `identity.grants` without its slices | 1,148 |",
                ),
            ),
            "the document: a wrong size": ("the table says 867", text(DOC, "| 4,096 | 868 |", "| 4,096 | 867 |")),
            "the document: a close that leaves the connection open": (
                "BadSessionProof: a close leaves it open",
                text(
                    DOC,
                    "| `BadSessionProof` | error, close | -32000 | `Empty` | `session.bind` | closed | gone |",
                    "| `BadSessionProof` | error, close | -32000 | `Empty` | `session.bind` | same | gone |",
                ),
            ),
            "the document: a ragged table": (
                "a table with uneven rows",
                text(DOC, "| `tip` | — |", "| `tip` | — | — |"),
            ),
            "the document: a staged size": ("the staged sizes", text(DOC, "| A `Run` | 72 |", "| A `Run` | 64 |")),
            "the document: a write call left out": (
                "the sets of calls",
                text(
                    DOC,
                    "The 12 commands, `entry.submit`, `write.begin`, `write.finish` |",
                    "The 12 commands, `entry.submit`, `write.finish` |",
                ),
            ),
            "the document: a reason without a remedy": (
                "a reason without its remedy",
                text(DOC, "| `Acl` | `chmod -N`", "| `Mode` | `chmod -N`"),
            ),
            "the document: a position's layout": (
                "the positions",
                text(DOC, "| `anchor.list` | `h: u64 ‖ OpId[32]` |", "| `anchor.list` | `OpId[32] ‖ h: u64` |"),
            ),
            r1 + "the document: Gap leaves the assembly": (
                "AssemblyBroken:Gap: its assembly",
                text(DOC, "or beyond the last part | same | gone |", "or beyond the last part | same | same |"),
            ),
            r1 + "the document: a read token's order": (
                "a read token's order",
                text(
                    DOC,
                    "`query[32] ‖ version fingerprint[32] ‖ order: u8 (1)",
                    "`query[32] ‖ version fingerprint[32] ‖ order: u8 (0)",
                ),
            ),
            r1 + "the document: the bound on a document set": (
                "bounds: [(('Scope', 'docs'), (0, 30000))",
                text(DOC, "`set<DocId>[0..30000]`", "`set<DocId>[0..30001]`"),
            ),
            "S2: a new method": (
                "methods: ['tree.walk']",
                text(S2, "`tree.list(branch", "`tree.walk(branch, at)`, `tree.list(branch"),
            ),
            "S2: a new code": (
                "codes: ['HelloTwice']",
                text(S2, "| `HelloRequired` | §3 |", "| `HelloRequired`, `HelloTwice` | §3 |"),
            ),
            "code.rs: a new recorded code": (
                "('receipt', 'Other')",
                text(CODE, 'UnknownBase => "UnknownBase",', 'UnknownBase => "UnknownBase",\n        Other => "Other",'),
            ),
        }
    )
    # Examples dropped, or used where they do not fit.
    doc(
        {
            "dropped: a refusal": ("('S2 §4.2', 'base64 whitespace')", without("strict.base64-whitespace")),
            "dropped: a method": (
                "('call', 'tree.delete')",
                both(
                    *map(
                        without,
                        (
                            "tree.delete",
                            "tree.restore.done",
                            "tree.resolve.trash",
                            "stream.commit.tree",
                            "stream.commit.unseen",
                            "bytes.whole",
                            "bytes.whole.part",
                            "bytes.whole.begin",
                        ),
                    )
                ),
            ),
            "dropped: a reset": ("('SnapshotTooLarge', 'reset')", without("stream.reset.snapshot")),
            "dropped: an optional member's other form": (
                "AliasRow.name absent",
                text(DOC, "| `name` | `Text` | Sliced |", "| `name?` | `Text` | Sliced |"),
            ),
            "dropped: a link of a chain": ("no example write.abort", without("write.abort")),
            r1 + "another fault under a refusal's name": (
                "('S2 §4.2', 'base64 pad bits')",
                ex("strict.base64-pad-bits", "send.params.frames[0]", value="Zg"),
            ),
            "the chain runs in another order": (
                "stream.ack.commit: no pushes[1].params.cursor",
                ex("stream.ack.commit", "before", f=lambda b: list(reversed(b))),
            ),
            r1 + "the write before a bind left out": (
                "session.bind.after-write: reply: the members",
                ex("session.bind.after-write", "before", drop=True),
            ),
            r1 + "a first grant on a store that has one": (
                "entry.submit: " + REFUSED,
                ex("entry.submit", "store", value="store_S"),
            ),
            r1 + "a command with a clock it must not have": (
                "history.list: reply.result.rows[0]: the members",
                ex("history.list", "limits", drop=True),
            ),
            "a connection of no known kind": (
                "doc.edit.resend.next-connection: its connection or session",
                ex("doc.edit.resend.next-connection", "connection", value="old"),
            ),
            "a first message not said to be one": (
                "hello.required: " + ANSWERED,
                ex("hello.required", "session", drop=True),
            ),
            "a value that replays differently, not marked": (
                "tree.list: its volatile paths: ['result.version.frontier_ref']",
                ex("tree.list", "volatile", value=[]),
            ),
            "a value marked that does not": (
                "tree.list: its volatile paths: ['result.next']",
                ex("tree.list", "volatile", value=["result.version.frontier_ref", "result.next"]),
            ),
            "two sets under one ref": (
                "identity.grants.at: reply.result.governance.frontier_ref: one name for two things",
                copied(
                    "identity.grants.at",
                    "reply.result.governance.frontier_ref",
                    "identity.grants.at",
                    "reply.result.version.frontier_ref",
                ),
            ),
        }
    )
    # Commands, receipts and records.
    doc(
        {
            "a command's digest": ("doc.edit: " + REFUSED, ex("doc.edit", "send.params.digest", f=flip)),
            "a command's text": (
                "doc.edit: " + REFUSED,
                ex("doc.edit", "send.params.input.splices[0].text", value="x"),
            ),
            "a command's key, in the call and the receipt": (
                "doc.create: " + REFUSED,
                both(
                    ex("doc.create", "send.params.creating_key", f=flip),
                    ex("doc.create", RECEIPT + ".creating_key", f=flip),
                ),
            ),
            "a receipt's fingerprint": (
                "doc.edit: reply.result.outcome.receipt.fingerprint",
                ex("doc.edit", RECEIPT + ".fingerprint", f=flip),
            ),
            "a receipt's op, resealed": (
                "doc.edit: reply.result.outcome.receipt.fingerprint",
                receipted("doc.edit", RECEIPT, 1, lambda r: r["ops"][0].update(op=flip(r["ops"][0]["op"]))),
            ),
            "an op reported as a duplicate, resealed": (
                "doc.edit: reply.result.outcome.receipt.fingerprint",
                receipted("doc.edit", RECEIPT, 1, lambda r: r["ops"][0].update(new=False)),
            ),
            "a receipt for another request": (
                "doc.edit: reply.result.outcome.receipt.request_id",
                ex("doc.edit", RECEIPT + ".request_id", f=flip),
            ),
            "an unknown code": (
                "is no recorded code",
                ex("receipt.BadSignature", RECEIPT + ".state.rejected.code", value="RequestConflict"),
            ),
            r1 + "a status for another key": (
                "request.status: reply.result.outcome.receipt.creating_key",
                ex("request.status", RECEIPT + ".creating_key", f=flip),
            ),
            r1 + "a command that waits": (
                "redo.ops.done: reply.result: the members ['outcome'], the model has ['outcome', 'next_base']",
                both(
                    ex(
                        "redo.ops.done",
                        "reply.result",
                        value={"outcome": {"waiting": {"count": 0, "judgment": "00" * 16}}},
                    ),
                    ex("redo.ops.done", "volatile", value=["result.outcome.waiting.judgment"]),
                ),
            ),
            r1 + "a committed command without next_base": (
                "doc.edit: reply.result: the members",
                both(ex("doc.edit", "reply.result.next_base", drop=True), ex("doc.edit", "volatile", value=[])),
            ),
            "a next_base on an alias write": (
                "branch.alias.put: reply.result: the members ['outcome', 'next_base'], the model has ['outcome']",
                ex("branch.alias.put", "reply.result.next_base", add=True, value={"unavailable": {"count": "1"}}),
            ),
            r1 + "a digest the host did not compute": (
                "row.digest: reply.error.data.detail.computed",
                ex("row.digest", DETAIL + ".computed", value="00" * 32),
            ),
            r1 + "the fingerprint of a receipt with a long detail": (
                "a receipt's two detail pages: the fingerprint",
                both(
                    ex("receipt.wide-detail", RECEIPT + ".fingerprint", value="00" * 32),
                    *(ex("request.detail.detail-%d" % i, "send.params.fingerprint", value="00" * 32) for i in (0, 1)),
                ),
            ),
            r1 + "a next base wider than it can be": (
                "next-base.unavailable: reply.result.next_base.unavailable.count",
                ex("next-base.unavailable", "reply.result.next_base.unavailable.count", value="600000"),
            ),
            r1 + "an entry's refusal without its op": (
                "DependsOnRejectedRequest: its failing op",
                receipted(
                    "receipt.DependsOnRejectedRequest", RECEIPT, 2, lambda r: r["state"]["rejected"].pop("failing")
                ),
            ),
            r1 + "an entry's refusal sealed as a command's": (
                "DependsOnRejectedRequest: only an entry gets it",
                both(
                    receipted("receipt.DependsOnRejectedRequest", RECEIPT, 1, lambda r: None),
                    ex("receipt.DependsOnRejectedRequest", "form", drop=True),
                ),
            ),
            r1 + "an OpId for a frame that has none": (
                "Malformed{framing}: its failing op's ID",
                receipted(
                    "receipt.Malformed{framing}",
                    RECEIPT,
                    2,
                    lambda r: r["state"]["rejected"]["failing"].update(op="11" * 32),
                ),
            ),
            "a tree code whose nodes do not show it": (
                "NodeChanged:name: its nodes do not show it",
                receipted("receipt.NodeChanged:name", RECEIPT, 1, redetail(lambda b: b.replace(b"b.md", b"a.md"))),
            ),
            r1 + "a placed target called trashed": (
                "TargetTrashed: its nodes do not show it",
                receipted("receipt.TargetTrashed", RECEIPT, 1, redetail(lambda b: b.replace(b"\xff" * 32, b"\0" * 32))),
            ),
            "an S1 vector changed": (
                "not S1's vector",
                receipted(
                    "receipt.s1.X1-rejected-base-conflict-run-broken",
                    RECEIPT,
                    1,
                    lambda r: (
                        r.update(request_id=flip(r["request_id"])) or redetail(lambda b: b[:-1] + bytes([b[-1] ^ 1]))(r)
                    ),
                ),
            ),
            "a missing list that is not the entry's": (
                "request.missing: reply.result.missing[0]",
                ex("request.missing", "reply.result.missing[0]", f=flip),
            ),
            "another key's claim shown": (
                "request.status.other-key: reply.result.outcome",
                ex("request.status.other-key", "reply.result.outcome", value="waiting"),
            ),
        }
    )
    # Reads and tokens.
    doc(
        {
            "a version's fingerprint": (
                "tree.list: reply.result.version.fingerprint",
                ex("tree.list", "reply.result.version.fingerprint", f=flip),
            ),
            "a version's heads left out": (
                "tree.list: reply.result.version: the members",
                ex("tree.list", "reply.result.version.heads", drop=True),
            ),
            "an unknown member in a result": (
                "tree.list: reply.result: the members ['version', 'nodes', 'total']",
                ex("tree.list", "reply.result.total", add=True, value=2),
            ),
            "a null in a result": (
                "tree.list: reply.result: the members ['version', 'nodes', 'next']",
                ex("tree.list", "reply.result.next", add=True, value=None),
            ),
            "a run that is too short": (
                "view.get.doc: reply.result.parts[0].doc.runs[0].len",
                ex("view.get.doc", "reply.result.parts[0].doc.runs[0].len", value=1),
            ),
            "a page token for another query": (
                "tree.list.page-1: reply.result: the members ['version', 'nodes', 'next']",
                ex("tree.list.page-1", "send.params.parent", f=flip),
            ),
            "a damaged page token": (
                "tree.list.page-1: reply.result.next",
                ex("tree.list.page-1", "reply.result.next", f=lambda t: "B" + t[1:]),
            ),
            r1 + "a page token without its position": (
                "tree.list.page-1: reply.result.next",
                both(
                    ex("tree.list.page-1", "reply.result.next", f=resealed(lambda b: b[:64])),
                    copied("tree.list.page-2", "send.params.page", "tree.list.page-1", "reply.result.next"),
                ),
            ),
            r1 + "an anchor's token at the wrong height": (
                "anchor.list.page-1: reply.result.next",
                both(
                    ex("anchor.list.page-1", "reply.result.next", f=resealed(lambda b: b[:65] + u64(4) + b[73:])),
                    copied("anchor.list.page-2", "send.params.page", "anchor.list.page-1", "reply.result.next"),
                ),
            ),
            "a cut inside a run, one character off": (
                "view.get.page-1: its next",
                both(
                    ex("view.get.page-1", "reply.result.next", f=resealed(lambda b: b[:-4] + u32(2))),
                    copied("view.get.page-2", "send.params.page", "view.get.page-1", "reply.result.next"),
                ),
            ),
            "a cut inside an alias, one character off": (
                "the alias pages: its next",
                both(
                    ex("branch.alias.list.page-1", "reply.result.next", f=resealed(lambda b: b[:-4] + u32(3))),
                    copied(
                        "branch.alias.list.page-2", "send.params.page", "branch.alias.list.page-1", "reply.result.next"
                    ),
                ),
            ),
            r1 + "a history row under another op's ID": (
                "history.list.kinds: reply.result.rows[1].op_id",
                copied(
                    "history.list.kinds",
                    "reply.result.rows[1].op_id",
                    "history.list.kinds",
                    "reply.result.rows[0].op_id",
                ),
            ),
            "a fragment's author": (
                "a row's fixed fields",
                ex("history.list.fragment-2", "reply.result.rows[0].author", f=flip),
            ),
            "a grant that does not hash to its ID": (
                "a row's op_id",
                ex("identity.grants.kinds", "reply.result.rows[2].payload.grant.caps", value=3),
            ),
            "a grant's rows out of order": (
                "the grants of every kind: result.rows[0].op_id",
                ex("identity.grants.kinds", "reply.result.rows", f=lambda r: [r[1], r[0]] + r[2:]),
            ),
        }
    )
    # The session and the envelope.
    doc(
        {
            r1 + "a signed constant": (
                "hello: reply.result.limits.message_bytes",
                ex("hello", "reply.result.limits.message_bytes", value=17),
            ),
            r1 + "a capability nobody asked for": (
                "hello.capability: " + ANSWERED,
                ex("hello.capability", "send.params.required_capabilities", value=[]),
            ),
            r1 + "an error's number as a string": (
                "envelope.batch: reply.error.code: the model has -32600",
                ex("envelope.batch", "reply.error.code", value="-32600"),
            ),
            "a session proof": (
                "session.bind: " + REFUSED,
                ex("session.bind", "send.params.signature", f=lambda s: "B" + s[1:]),
            ),
            "a wrong refusal": (
                "strict.null: reply.error.data.detail.rule",
                ex("strict.null", DETAIL + ".rule", value="Type"),
            ),
            "a wrong field": (
                "strict.null: reply.error.data.detail.field",
                ex("strict.null", DETAIL + ".field", value="at"),
            ),
            "a refusal of a legal call": (
                "equal.surrogate-pair: " + ANSWERED,
                both(
                    ex("equal.surrogate-pair", "volatile", value=[]),
                    ex(
                        "equal.surrogate-pair",
                        "reply",
                        value=error("InvalidParams", -32602, field="input", rule="Surrogate"),
                    ),
                ),
            ),
            "a legal answer to a bad call": (
                "strict.null: " + REFUSED,
                copied("strict.null", "reply", "doc.edit", "reply"),
            ),
            "an answer to a notification": (
                "envelope.notification: its reply: the model has null",
                ex(
                    "envelope.notification",
                    "reply",
                    add=True,
                    value=error("InvalidRequest", -32600, None, reason="Method"),
                ),
            ),
            "another ID in the reply": ("doc.edit: reply.id", ex("doc.edit", "reply.id", value="c9")),
            "a close without its error": (
                "session.bind.bad-proof: its reply",
                ex("session.bind.bad-proof", "reply", drop=True),
            ),
            "an error without its close": (
                "session.bind.bad-proof: its close",
                ex("session.bind.bad-proof", "close", drop=True),
            ),
            "a wrong close code": ("envelope.call-id: its close", ex("envelope.call-id", "close.code", value=1011)),
            "members out of order": (
                "view.inclusion: reply.result: the members",
                ex("view.inclusion", "reply.result", f=lambda r: dict(reversed(list(r.items())))),
            ),
            r1 + "params judged by the client's order": (
                "strict.first-field: reply.error.data.detail.field",
                ex("strict.first-field", DETAIL + ".field", value="at"),
            ),
            r1 + "two members of a choice as another rule": (
                "strict.choice-two: reply.error.data.detail.rule",
                ex("strict.choice-two", DETAIL + ".rule", value="Variant"),
            ),
            r1 + "a lone surrogate refused before the assembler": (
                "write.part.surrogate: reply.error.code: -32602, the model has -32000",
                ex(
                    "write.part.surrogate",
                    "reply",
                    value=error("InvalidParams", -32602, "c2", field="data", rule="Surrogate"),
                ),
            ),
        }
    )
    # A fatal stop, a clean stop and the pipe.
    doc(
        {
            r1 + "a failed write without its outcome": (
                "StoreCorrupt: its outcome",
                ex("fatal.StoreCorrupt", DETAIL + ".outcome", drop=True),
            ),
            r1 + "a fatal error with another close": (
                "StoreCorrupt: its close",
                ex("fatal.StoreCorrupt", "close.reason", value="StoreIo"),
            ),
            "a read with an outcome": (
                "StoreCorrupt: its outcome",
                ex("fatal.read", DETAIL + ".outcome", add=True, value="unknown"),
            ),
            "a stop whose cause is not its close": (
                "StoreStopped: its cause",
                ex("fatal.queued", DETAIL + ".cause", value="StoreIo"),
            ),
            "a fatal error for a key that no store has": (
                "no store with its key",
                ex("fatal.StoreIo", "send.params.creating_key", f=flip),
            ),
            "a clean stop with a reason": (
                "clean-stop: its close code",
                ex("clean-stop", "close.reason", value="StoreIo"),
            ),
            "a start code without its detail": (
                "its detail: ['found']",
                ex("pipe.SchemaUnsupported", "pipe.event.failed.detail", value={}),
            ),
            r1 + "a path called too long": (
                "its path's length",
                copied(
                    "pipe.EndpointRefused.TooLong",
                    "pipe.event.failed.detail.path",
                    "pipe.EndpointRefused.Owner",
                    "pipe.event.failed.detail.path",
                ),
            ),
            "a system error without its number": (
                "its detail: ['errno', 'path', 'reason']",
                ex("pipe.EndpointRefused.Io", "pipe.event.failed.detail.errno", drop=True),
            ),
        }
    )
    # Assemblies and the assembled bytes.
    part = {"jsonrpc": "2.0", "id": "c2", "result": {"received": 0}}
    doc(
        {
            "an assembly that forgives a gap": (
                "write.part.gap: " + REFUSED,
                ex("write.part.gap", "reply", value=part),
            ),
            "an assembly with a wrong progress": (
                "write.begin.again: reply.result.received",
                ex("write.begin.again", "reply.result.received", value=0),
            ),
            "an assembly that outlives its break": (
                "write.part.after-broken: " + ANSWERED,
                ex("write.part.after-broken", "before", f=lambda b: b[:-1]),
            ),
            "assembled bytes with another fault": (
                "bytes.trailing: reply.error.data.detail.rule",
                ex("bytes.trailing", DETAIL + ".rule", value="Length"),
            ),
            r1 + "the method judged before the header's end": (
                "bytes.method-after-version: reply.error.code: -32601, the model has -32602",
                ex("bytes.method-after-version", "reply", value=error("MethodNotFound", -32601, "c3")),
            ),
            "a part one byte short": ("write.entry: reply: the members", cut_fill("write.entry.part-0")),
            "a wide set's fingerprint": (
                "frontier.two.finish: reply.result.version.fingerprint",
                ex("frontier.two.finish", "reply.result.version.fingerprint", f=flip),
            ),
        }
    )
    # Streams.
    doc(
        {
            r1 + "a snapshot's size": (
                "stream.open.doc: pushes[2].params.bytes",
                ex("stream.open.doc", "pushes[2].params.bytes", value="0"),
            ),
            r1 + "a snapshot's parts": (
                "stream.open.doc: pushes[2].params.parts",
                ex("stream.open.doc", "pushes[2].params.parts", value=2),
            ),
            r1 + "a message's number": (
                "stream.commit: pushes[0].params.message",
                ex("stream.commit", "pushes[0].params.message", value="999"),
            ),
            r1 + "a commit with the snapshot's cursor": (
                "stream.commit: pushes[1].params.cursor",
                copied("stream.commit", "pushes[1].params.cursor", "stream.open.doc", "pushes[2].params.cursor"),
            ),
            r1 + "an acknowledgement of what was not sent": (
                "stream.ack: " + REFUSED,
                ex("stream.ack", "send.params.consumed_message", value="400"),
            ),
            "a commit with the version before it": (
                "stream.commit: pushes[1].params.version",
                copied("stream.commit", "pushes[1].params.version", "stream.open.doc", "pushes[0].params.version"),
            ),
            "a change at another place": (
                "stream.commit: pushes[0].params.content",
                ex("stream.commit", "pushes[0].params.content.text[0].delete.pos", value=0),
            ),
            "a page token in a cursor's place": (
                "stream.open.doc: pushes[2].params.cursor",
                copied("stream.open.doc", "pushes[2].params.cursor", "tree.list.page-1", "reply.result.next"),
            ),
            "more sent than the credit": (
                "stream.open.credit: pushes: 3 elements, the model has 2",
                copied("stream.open.credit", "pushes", "stream.open.doc", "pushes"),
            ),
            "a reset one byte early": (
                "stream.reset.snapshot.exact: pushes: 3 elements, the model has 1",
                ex("stream.reset.snapshot.exact", "limits.snapshot_bytes", value=233),
            ),
            r1 + "a generation with another's prefix": (
                "stream.resume.prefix: reply.error.message",
                ex("stream.resume.prefix", "reply", value=error("CursorInvalid:StateMismatch")),
            ),
            "an eviction of a cursor that was bad anyway": (
                "without CursorInvalid:Evicted the model answers",
                ex("stream.resume.evicted", "send.params.cursor", f=resealed(lambda b: b[:-1] + bytes([b[-1] ^ 1]))),
            ),
        }
    )
    return out


def cut_fill(name):
    """Takes the last byte off a generated part."""

    def change(x):
        fill = find(x, name)["fill"]["send.params.data"]
        fill["to"] -= 1

    return change


# ------------------------------------------------------------------ running them
def report(inputs):
    """What check.py says of these inputs; None: it accepts them."""
    try:
        check.run(inputs)
    except Bad as b:
        return str(b)
    except (Fault, Syntax, *STUMBLES) as b:
        return "a crash: %s: %s" % (type(b).__name__, b)
    return None


def one_control(args):
    inputs, name = args
    x = copy.deepcopy(inputs[:4]) + [inputs[4]]
    says, change = cases()[name]
    change(x)
    return name, says, report(x)


def controls(inputs):
    names = list(cases())
    failed = 0
    with multiprocessing.get_context("fork").Pool() as pool:
        for name, says, got in pool.imap(one_control, [(inputs, n) for n in names]):
            ok = got is not None and says in got and "malformed" not in got and "a crash" not in got
            failed += not ok
            print("%-7s %s%s" % ("found" if ok else "MISSED", name, "" if ok else ": " + str(got)[:400]))
    need(not failed, "%d controls were missed" % failed)
    print("%d controls, each found by its own rule" % len(names))


# ------------------------------------------------------------------ the sweep
STUMBLES = (KeyError, IndexError, TypeError, ValueError, AttributeError)
EXPECTED = ("reply", "pushes", "close", "http", "volatile", "pipe", "form", "method", "repeat")
GIVEN = ("send", "fill", "http", "raw", "before", "limits", "use", "session", "connection", "binary", "store", "size")


def places(v, path):
    """Every single change of a JSON value: (its path, what is done, the changed value)."""
    if isinstance(v, dict):
        for k in v:
            yield "%s.%s" % (path, k), "drop", {a: b for a, b in v.items() if a != k}
            for at, how, new in places(v[k], "%s.%s" % (path, k)):
                yield at, how, {a: new if a == k else b for a, b in v.items()}
    elif isinstance(v, list):
        if v:
            yield path, "drop the last", v[:-1]
            yield path, "repeat the last", v + [v[-1]]
        if len(v) > 1:
            yield path, "drop the first", v[1:]
            yield path, "reverse", v[::-1]
        for i in sorted(set(range(min(len(v), 4))) | set(range(max(len(v) - 1, 0), len(v)))):
            for at, how, new in places(v[i], "%s[%d]" % (path, i)):
                yield at, how, v[:i] + [new] + v[i + 1 :]
    elif isinstance(v, bool):
        yield path, "negate", not v
    elif isinstance(v, int):
        yield path, "add 1", v + 1
        yield path, "take 1", v - 1
        yield path, "as a string", str(v)
    elif isinstance(v, str):
        if re.fullmatch(r"(0|[1-9][0-9]*)", v):
            yield path, "add 1", str(int(v) + 1)
            if v != "0":
                yield path, "zero", "0"
            yield path, "as a number", int(v)
        elif v:
            yield path, "another first character", ("0" if v[0] != "0" else "1") + v[1:]
            yield path, "without the last character", v[:-1]
            yield path, "empty", ""
        else:
            yield path, "not empty", "x"
    elif v is None:
        yield path, "a string for null", "x"


def swept(args):
    """What check.py does not find of the single changes of one example, and how many made it stumble."""
    inputs, name = args
    run = check.Run(*inputs)
    run.catalog()
    e = run.by_id[name]
    given = [k for k in GIVEN if k in e]
    expected = [k for k in EXPECTED if k in e]
    count, missed, stumbled = 0, [], 0
    play = names = None
    if e["class"] == "host":
        play = check.Play(run, check.filled(e))
        got, names = play.all(), ({}, {})
        for n in e.get("before", []):
            run.compare(check.filled(run.named(n)), play.actual[n], names)
    for part in expected + given:
        options = [(part, "drop", None)] + list(places(e[part], part))
        for at, how, new in options:
            x = {k: new if k == part else v for k, v in e.items() if k != part or (at, how) != (part, "drop")}
            count += 1
            if play and part in EXPECTED:
                try:
                    run.compare(check.filled(x), got, copy.deepcopy(names))
                except Bad:
                    continue
                except STUMBLES:
                    stumbled += 1
                    continue
            else:
                found = run.one(x)
                if found:
                    stumbled += found[0].startswith("malformed")
                    continue
                run.by_id[name] = x
                try:
                    run.pages()
                except (Bad, Fault, Syntax):
                    continue
                except STUMBLES:
                    stumbled += 1
                    continue
                finally:
                    run.by_id[name] = e
            missed.append((e["class"], name, at, how))
    return count, missed, stumbled


def retyped(t):
    """Other types for a cell: another width, the other collection, another form."""
    for old, new in (
        ("u8", "u16"),
        ("u16", "u32"),
        ("u32", "u64"),
        ("u64", "u32"),
        ("list<", "set<"),
        ("set<", "list<"),
        ("`Text`", "`OpId`"),
        ("<Text>", "<OpId>"),
        ("bool", "u8"),
        ("Base64", "Text"),
    ):
        if re.search(r"(?<![a-z0-9])" + re.escape(old), t):
            yield re.sub(r"(?<![a-z0-9])" + re.escape(old), new, t, count=1)
    if re.search(r"`(OpId|DocId|Digest|ActorId|SignerKey|NodeId|AnchorId|Hash|RepoId)`", t):
        yield "`RequestId`"
    if re.search(r"`(RequestId|BranchId|IntentId)`", t):
        yield "`OpId`"


def rewritten(head, cells):
    """Every change of one table row that the checker should find: (what is done, the new cells or None)."""

    def put(i, v):
        return cells[:i] + [v] + cells[i + 1 :]

    yield "drop", None
    if head[0] in ("Field", "Variant"):
        name = cells[0].strip("`")
        yield "rename", put(0, "`%s`" % ("x_" + name))
        if head[0] == "Field":
            yield "optional", put(0, "`%s`" % (name[:-1] if name.endswith("?") else name + "?"))
        for t in retyped(cells[1]):
            yield t, put(1, t)
    elif head[0] == "Code":
        yield "carried as", put(1, {"error": "error, close", "error, close": "error"}.get(cells[1], "error"))
        yield "number", put(2, "-32001")
        yield "detail", put(3, "`ClockDetail`" if cells[3] == "`Empty`" else "`Empty`")
        yield "connection", put(5, {"same": "closed"}.get(cells[5], "same"))
        yield "assembly", put(6, {"same": "gone"}.get(cells[6], "same"))
    elif head[0] == "Case":
        for i in (1, 2):
            if cells[i].replace(",", "").isdigit():
                yield head[i], put(i, "{:,}".format(int(cells[i].replace(",", "")) // (2 if i == 1 else 1) - (i == 2)))
    elif head[0] in ("Entry", "Method", "Kind", "Close code"):
        for i, c in enumerate(cells):
            if re.search(r"[0-9]", c):
                yield head[i], put(i, re.sub(r"[0-9]+", lambda m: str(int(m.group()) + 1), c, count=1))


def table_changes(doc):
    """Every change of the document's tables: (line, where, what is done, the new line or None)."""
    lines, head, title = doc.split("\n"), None, ""
    for i, line in enumerate(lines):
        if line.startswith("#"):
            title = line.strip("# ")
        if not line.startswith("|"):
            head = None
            continue
        cells = [c.strip() for c in re.split(r"(?<!\\)\|", line)[1:-1]]
        if head is None:
            head = cells
        elif not re.fullmatch(r"[-:| ]+", line) and head[0] != "#":
            for how, new in rewritten(head, cells):
                yield i, "%s: %s" % (title, cells[0]), how, None if new is None else "| %s |" % " | ".join(new)


def table_swept(args):
    """Whether check.py finds this change of one row, and by a rule."""
    inputs, (i, where, how, new) = args
    lines = inputs[DOC].split("\n")
    lines[i : i + 1] = [] if new is None else [new]
    try:
        run = check.Run("\n".join(lines), *inputs[1:])
        run.catalog()
        for e in run.data["examples"]:
            found = run.one(e)
            if found:
                return where, how, True, not found[0].startswith("malformed")
        run.pages()
        run.coverage()
        run.sizes()
    except (Bad, Fault, Syntax):
        return where, how, True, True
    except Exception:  # A table that cannot be read is a change found, but by no rule.
        return where, how, True, False
    return where, how, False, False


# What check.py does not find of the changes to what the host answers, and to a typed example's call.
ACCEPTED = (
    # (class, example, place, change, why it is no fault)
    (
        r".*",
        r".*",
        r".*\.(frontier_ref|judgment)",
        r"another first character",
        "a name that the host makes up, used once",
    ),
    (r"host", r".*", r".*\.received_ms_local", r"add 1", "the host's clock"),
    (r"host", r".*", r"volatile", r"reverse", "a set of paths"),
    (
        r"codec",
        r"receipt\..*",
        r".*\.request_id",
        r"another first character",
        "a request of its own; the fingerprint leaves it out",
    ),
    (
        r"codec",
        r"(fatal|row|stream\.resume)\..*",
        r"send\..*",
        r"another first character|add 1",
        "a legal call too; the error is not its fault",
    ),
    (r"codec", r"pipe\..*", r".*\.(errno|found)", r"(add|take) 1", "the system's number, or a later schema's"),
    (
        r"codec",
        r"request\.detail\.detail-[01]",
        r"fill\..*",
        r".*",
        "the same bytes: a default, or what the cut leaves out",
    ),
)


def sweep(inputs):
    names = [e["id"] for e in inputs[DATA]["examples"]]
    total, same, bad, used, stumbled = 0, 0, [], set(), 0
    with multiprocessing.get_context("fork").Pool() as pool:
        for n, missed, odd in pool.imap_unordered(swept, [(inputs, n) for n in names], chunksize=4):
            total += n
            stumbled += odd
            for kind, name, at, how in missed:
                if kind == "host" and re.split(r"[.\[]", at)[0] in GIVEN:
                    same += 1  # The model gives the changed call the same answer: an example as good.
                    continue
                rules = [
                    i
                    for i, r in enumerate(ACCEPTED)
                    if all(re.fullmatch(a, b) for a, b in zip(r, (kind, name, at, how)))
                ]
                used |= set(rules)
                if not rules:
                    bad.append("%s: %s: %s" % (name, at, how))
    need(not bad, "changes that nothing finds:\n" + "\n".join(sorted(bad)))
    need(
        len(used) == len(ACCEPTED),
        "a reason that nothing needs: %s" % [r for i, r in enumerate(ACCEPTED) if i not in used],
    )
    print(
        "%d changes of one value: each found, but for %d calls with the same answer and %d accepted kinds; %d by no rule, "
        "but by a value the checker could not read" % (total, same, len(ACCEPTED), stumbled)
    )
    rows = list(table_changes(inputs[DOC]))
    with multiprocessing.get_context("fork").Pool() as pool:
        got = list(pool.imap_unordered(table_swept, [(inputs, r) for r in rows], chunksize=4))
    bad = ["%s: %s" % (where, how) for where, how, found, _ in got if not found]
    need(not bad, "changes of the document's tables that nothing finds:\n" + "\n".join(sorted(bad)))
    print(
        "%d changes of the document's tables: each found, %d by no rule"
        % (len(rows), sum(not rule for *_, rule in got))
    )
