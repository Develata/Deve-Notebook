"""Byte examples for adoption-store.md, independent of the product.

gtimeout 60 python3 -B store_vectors.py [--print]
"""
from hashlib import sha256
import json
from pathlib import Path
from struct import pack
import sys

HERE = Path(__file__).resolve().parent / "tests"
ZERO = bytes(32)
REPO, TREE, DECISION = (bytes([i]) + ZERO for i in (0, 1, 3))
MAIN = bytes(17)
PERSON = b"P" + bytes(31)


def u32(n):
    return pack(">I", n)


def u64(n):
    return pack(">Q", n)


def blob(value):
    return u32(len(value)) + value


def ordered(*items):
    assert len(set(items)) == len(items)
    return u32(len(items)) + b"".join(sorted(items))


def compact(obj):
    return json.dumps(obj, ensure_ascii=False, separators=(",", ":")).encode()


def originals():
    ids, bodies, frames = {}, {}, {}
    for row in (HERE / "rules2-vectors.txt").read_text().splitlines():
        label, op, body, signature = row.split()
        ids[label] = bytes.fromhex(op)
        bodies[label] = bytes.fromhex(body)
        frames[label] = blob(bodies[label]) + bytes.fromhex(signature)
        assert sha256(b"deve-notebook.op-id\0" + bodies[label]).digest() == ids[label]
    ids.update({name: bytes.fromhex(value) for name, value in {
        "g1": "60ae65669adf69cac73e2b59e3bc9230c5c2da64f6dc51b95e96ca231478f67e",
        "g2": "35d3e317a070a5691d62767f76ffab0808783295ca2bc9bfa67eb3c4c2c8ce04",
        "c0": "978ba57a1dd07380ceed222116e47541eb75b83bb1c74173c6cb9bab06cc429d",
        "t0": "0aac3d8f8b127b8b6f0cbb7f352c5aaa0e6d104a77efdf3ea7278f5b7a3eb9b4",
        "k1": "9fca2c8ec1eb3de9f3dd94e822f53458bb87a35bc5cbbd843722c43eddbe12ef",
    }.items()})
    return ids, bodies, frames


def covers(records):
    # (physical D, origin B, local parents, evidence). Work by IDs, never sequence numbers.
    candidates = set(records)
    for target, origin, parents, evidence in records.values():
        direct = target in (REPO, DECISION)
        for dep in parents + (evidence if direct else []):
            other, line = records[dep][:2]
            if target == other and (direct or line == origin):
                candidates.discard(dep)
    out = {}
    for op in candidates:
        target = records[op][0]
        out.setdefault(REPO if target == DECISION else target, set()).add(op)
    return out


def groups(directory):
    parts = [b"deve.sync.heads\0" + bytes([i]) for i in range(256)]
    for target, heads in sorted(directory.items()):
        assert len(target) == 33 and heads
        parts[target[1]] += target + u64(len(heads)) + b"".join(sorted(heads))
    return parts


def sync(ids, doc, fork):
    fixed = MAIN + bytes(16)
    proposal = b"\0" + b"B" * 16 + bytes(16)
    records = {}

    def add(name, target, line, parents=(), evidence=()):
        records[ids[name]] = (target, line, [ids[i] for i in parents], [ids[i] for i in evidence])

    add("g1", REPO, fixed)
    add("g2", REPO, fixed)
    add("c0", TREE, fixed, (), ["g1"])
    add("t0", doc, fixed, (), ["c0"])
    add("k1", doc, proposal, ["t0"], ["g2"])
    add("G", REPO, fixed, ["g1", "g2"])
    add("I", doc, proposal, ["k1"])
    add("D", DECISION, proposal, ["I"])
    add("R", REPO, fixed, ["G"], ["D"])
    add("F", REPO, fork, ["R"])
    add("H", REPO, fixed, ["G"])
    add("U", DECISION, fork, ["c0", "t0"], ["F"])
    add("C", DECISION, fork, ["U"])
    add("E", DECISION, fork, ["U"], ["C", "H"])
    add("T", REPO, fork, ["F", "H"], ["E"])
    add("X", REPO, fixed, ["T"])
    directory = covers(records)
    assert directory == {REPO: {ids[k] for k in "XDE"}, TREE: {ids["c0"]},
                         doc: {ids["t0"], ids["I"]}}
    parts = groups(directory)
    assert parts == groups(covers(dict(reversed(list(records.items())))))
    assert len(parts[0]) == len(b"deve.sync.heads\0") + 1 + 2 * 41 + 4 * 32
    wrong = {**directory, doc: directory[doc] | {ids["U"]}}
    assert groups(wrong) != parts
    wrong = {**records, ids["E"]: (DECISION, fork, [ids["U"]], [])}
    assert groups(covers(wrong)) != parts
    assert parts[0] != parts[0].replace(u64(3), u32(3), 1)
    for i in (0, 1, doc[1]):
        yield f"sync-{i:02x}", parts[i]
    yield "sync-all", b"".join(sha256(p).digest() for p in parts)


def requests(ids, repo, fork, grant):
    prefix = b"deve-notebook.request-digest\0\0\1" + repo
    doc = ids["c0"]
    b = b"\0" + b"B" * 16
    intent = b"w" * 16
    q = fork + ordered(ids["C"]) + intent
    address = ids["U"] + u32(1)
    target = PERSON + (7).to_bytes(16, "big")
    v2 = {
        "doc.create": ZERO + q + blob(b"new.md"),
        "dir.create": ZERO + q + blob(b"new"),
        "tree.rename": doc + q + blob(b"lemma.md"),
        "tree.move": doc + q + ZERO,
        "tree.restore": doc + q + ZERO,
        "tree.delete": doc + q,
        "doc.edit": doc + q + b"\0\2" + blob("乙".encode()),
        "anchor.create": q + blob(b"lemma") + blob(b""),
        "undo.intent": q + target,
        "redo.ops": q + ordered(address),
        "branch.alias.put": blob(b"fork") + b"\1" + b + fork + intent,
        "branch.alias.remove": blob(b"fork") + fork + intent,
    }
    for method, args in v2.items():
        yield method, prefix + b"\1" + blob(method.encode()) + b"\0\2" + PERSON + args
    refusal = u32(1) + ids["I"] + u32(1) + u32(2)
    examples = [
        ("proposal.take", b + MAIN + ordered(ids["I"]) + ordered(ids["I"]) + intent + refusal),
        ("proposal.take", MAIN + b"\2" + ordered(ids["t0"]) + ordered() + intent),
        ("proposal.take", fork + MAIN + ordered(ids["T"]) + ordered(ids["R"]) + intent),
        ("proposal.decline", b + ordered(ids["I"]) + intent + refusal),
        ("proposal.merge", b + ordered(ids["I"]) + intent),
        ("proposal.restore", b + ordered(ids["R"]) + intent + ordered(ids["D"] + u32(0))),
        ("undo.adoption", ordered(ids["R"]) + intent + ids["R"]),
        ("undo.agent", fork + ordered(ids["T"]) + intent + PERSON),
    ]
    for i, (method, args) in enumerate(examples):
        yield f"{method}-{i}", prefix + b"\1" + blob(method.encode()) + b"\0\1" + PERSON + args
    yield "entry-grant", prefix + b"\2" + u32(1) + blob(grant)

def fixtures():
    ids, body, frames = originals()
    repo = body["G"][2:34]
    fork = b"\1" + ids["F"]
    doc = b"\2" + ids["c0"]
    yield "schema", b"\1" + u32(2)
    yield "op-U", b"\2\0\0\0\2\6\0" + DECISION + fork + b"\1" + u64(1) + b"\0"
    yield "log-U-key", DECISION + u64(1)
    yield "alias-main", b"\2" + bytes(33)
    yield "alias-fork", b"\2" + fork
    yield "aliases", blob(b"fork") + fork + blob(b"main") + MAIN
    yield "version", ordered(ids["C"], ids["R"])
    need = 178 + 8594 * 122
    assert need == 1048646
    detail = DECISION + u64(8594) + u64(need) + u64(1 << 20)
    assert len(detail) == 57 and detail[:33] == b"\3" + ZERO
    yield "detail-0011", detail
    yield "detail-0003", u64(2) + TREE + b"\1" + doc + b"\1"
    yield from requests(ids, repo, fork, frames["J"])
    yield from sync(ids, doc, fork)
    hx = {k: v.hex() for k, v in ids.items()}
    line = {"fork": hx["F"]}
    yield "history-U", compact({
        "op_id": hx["U"], "branch": line, "author": PERSON.hex(),
        "signer": body["U"][68:100].hex(), "grant": hx["G"], "intent": (b"U" * 16).hex(),
        "parents": [hx["t0"]], "auth_deps": [hx["F"]],
        "payload": {"decision": {"items": [{"index": 1, "undo": {
            "target_author": PERSON.hex(), "target_intent": f"{7:032x}"}}]}}, "more": False})
    yield "payload-E", compact({"decision": {"items": [
        {"index": 0, "cancel": {"op": hx["U"], "index": 1}}]}})
    masks = sorted([(hx["I"], 1, 2), (hx["k1"], 0, 1)])
    yield "payload-D", compact({"decision": {"items": [
        {"index": i, "mask": {"op": op, "from": lo, "to": hi}}
        for i, (op, lo, hi) in enumerate(masks)]}})
    yield "export", compact({"format": "deve-export", "version": 2, "repo": repo.hex(),
                             "per_dag": "0", "ordered": "16", "unadmitted": "0"}) + b"\n"


def main():
    rows = []
    for name, data in fixtures():
        rows.append(f"{name} {data.hex()} {sha256(data).hexdigest()}")
    result = "\n".join(rows) + "\n"
    if sys.argv[1:] == ["--print"]:
        print(result, end="")
    else:
        assert result == (HERE / "store-vectors.txt").read_text()
        print(f"{len(rows)} byte vectors verified, 256 sync groups, 3 negative controls")


if __name__ == "__main__":
    main()
