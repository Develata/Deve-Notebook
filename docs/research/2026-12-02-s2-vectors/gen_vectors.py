"""S2 §1: request digest and local session proof vectors.

Encodes, from the draft spec docs/work/2-s2.md §1 alone, the request digest of
both write forms (signed entries and commands) and the local session proof.
It reads no Rust code or output. The signed-entry frames are the published L0
frames (docs/research/2026-11-24-b5-vectors/vectors.json), read as data.

Hashing is SHA-256 (hashlib) and signing is Ed25519 (the `cryptography`
package), RFC 8032 deterministic. Run from the repository root:

    uv run --no-project --with cryptography==44.0.0 python docs/research/2026-12-02-s2-vectors/gen_vectors.py [--check]

Without --check it writes vectors.json next to this file; with it, it
compares its output with that file byte for byte. It exits 0 only if every
internal check passes (and, with --check, the output matches).

Single implementation: these vectors are evidence for the spec's reading
until the Rust encoder (P5, P6) reproduces them.
"""
import hashlib
import json
import os
import struct
import sys

from cryptography.hazmat.primitives.asymmetric.ed25519 import (
    Ed25519PrivateKey,
    Ed25519PublicKey,
)
from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat

HERE = os.path.dirname(os.path.abspath(__file__))
L0 = os.path.join(HERE, "..", "2026-11-24-b5-vectors", "vectors.json")
OUT = os.path.join(HERE, "vectors.json")

# §1, "Domain tags". NUL-terminated, distinct from B5's five.
TAG_REQUEST_DIGEST = b"deve-notebook.request-digest\0"
TAG_LOCAL_SESSION = b"deve-notebook.local-session\0"
B5_TAGS = [
    b"deve-notebook.op-id\0",
    b"deve-notebook.op-sig\0",
    b"deve-notebook.enrol-sig\0",
    b"deve-notebook.enrol-digest\0",
    b"deve-notebook.repo-id\0",
]

REQUEST_VERSION = 1
FORM_COMMAND = 0x01
FORM_SIGNED_ENTRY = 0x02
SESSION_VERSION = 1
PURPOSE_BIND = 0x01


# B5 §A.1 primitives, plus `blob` (§1).
def u8(n):
    return struct.pack(">B", n)


def u16(n):
    return struct.pack(">H", n)


def u32(n):
    return struct.pack(">I", n)


def string(text):
    b = text.encode("utf-8")
    return u32(len(b)) + b


def blob(b):
    return u32(len(b)) + b


def idset(ids):
    ids = sorted(ids)
    assert all(a < b for a, b in zip(ids, ids[1:])), "set items must be distinct"
    return u32(len(ids)) + b"".join(ids)


def intent(n):
    """IntentId::from_u64: 8 zero bytes, then n big-endian."""
    return bytes(8) + struct.pack(">Q", n)


def actor(name):
    """§F's actors: the ASCII name, zero-padded to 32 bytes."""
    b = name.encode("ascii")
    return b + bytes(32 - len(b))


# §1, "The request encoding".
def request_head(repo, form):
    return u16(REQUEST_VERSION) + repo + u8(form)


def signed_entry(repo, frames):
    assert frames, "a signed entry holds at least one frame"
    return request_head(repo, FORM_SIGNED_ENTRY) + u32(len(frames)) + b"".join(
        blob(f) for f in frames
    )


def command(repo, method, method_version, author, args):
    assert 1 <= len(method.encode("ascii")) <= 64
    return (
        request_head(repo, FORM_COMMAND)
        + string(method)
        + u16(method_version)
        + author
        + args
    )


INPUT_SPLICES = 0x01
INPUT_WHOLE = 0x02


def doc_edit_args(doc, branch, base, intent_id, merge, splices=None, whole=None):
    """`doc.edit`'s args (S2 §1.10, §6): the input is tagged splices or
    whole content, after the merge flag."""
    out = doc + branch + idset(base) + intent_id + u8(1 if merge else 0)
    if whole is None:
        out += u8(INPUT_SPLICES) + u32(len(splices))
        for pos, length, text in splices:
            out += u32(pos) + u32(length) + string(text)
    else:
        assert splices is None
        out += u8(INPUT_WHOLE) + string(whole)
    return out


def digest(request):
    return hashlib.sha256(TAG_REQUEST_DIGEST + request).digest()


# §1, "Local session binding".
def session_message(repo, challenge, key):
    assert len(challenge) == 32 and len(key) == 32
    return u16(SESSION_VERSION) + u8(PURPOSE_BIND) + repo + challenge + key


def main():
    check = "--check" in sys.argv[1:]
    with open(L0) as f:
        l0 = json.load(f)

    # Domain tags: distinct from B5's and prefix-free with them.
    tags = B5_TAGS + [TAG_REQUEST_DIGEST, TAG_LOCAL_SESSION]
    for a in tags:
        for b in tags:
            assert a == b or not b.startswith(a), (a, b)

    def frame(name):
        op = l0["ops"][name]
        body = bytes.fromhex(op["body"])
        sig = bytes.fromhex(op["signature"])
        assert len(sig) == 64 and int(op["body_len"]) == len(body)
        # The L0 OpId recomputes from the body (B5 §A.4).
        assert hashlib.sha256(B5_TAGS[0] + body).hexdigest() == op["op_id"]
        return u32(len(body)) + body + sig

    r1 = bytes.fromhex(l0["repos"]["R1"])
    g1, g2 = frame("g1"), frame("g2")
    g1_flipped = bytearray(g1)
    g1_flipped[-1] ^= 0x01  # the last signature byte
    g1_flipped = bytes(g1_flipped)

    out = {
        "spec": "docs/work/2-s2.md §1 (draft, 2026-12-02)",
        "tags": {
            "request_digest": TAG_REQUEST_DIGEST.decode("ascii").replace("\0", "\\0"),
            "local_session": TAG_LOCAL_SESSION.decode("ascii").replace("\0", "\\0"),
        },
        "inputs": {
            "repo": "R1 of the L0 vectors",
            "frames": "g1 and g2 of the L0 vectors, framed as u32 body_len || body || signature",
        },
        "signed_entries": {},
        "commands": {},
        "sessions": {},
    }

    def put_entry(name, frames, note):
        req = signed_entry(r1, frames)
        out["signed_entries"][name] = {
            "note": note,
            "request": req.hex(),
            "request_len": len(req),
            "digest": digest(req).hex(),
        }

    put_entry("E1", [g1], "one root-signed Grant (g1)")
    put_entry("E2", [g1, g2], "two root-signed Grants, in request order g1, g2")
    put_entry("E3", [g2, g1], "E2's frames in the other order: a different request")
    put_entry(
        "E4",
        [g1_flipped],
        "E1 with the last signature byte flipped: the signature is covered "
        "(the frame no longer verifies, which the digest does not check)",
    )

    # Commands: `doc.edit` with the provisional args of §1's vector table.
    c0 = bytes.fromhex(l0["ops"]["c0"]["op_id"])
    t0 = bytes.fromhex(l0["ops"]["t0"]["op_id"])
    main_branch = bytes(16)
    p = actor("P")
    base_args = dict(
        doc=c0,
        branch=main_branch,
        base=[t0],
        intent_id=intent(1000),
        merge=False,
        splices=[(0, 0, "hi "), (3, 2, "é")],
    )

    def put_cmd(name, author, args, note):
        req = command(r1, "doc.edit", 1, author, doc_edit_args(**args))
        out["commands"][name] = {
            "note": note,
            "request": req.hex(),
            "request_len": len(req),
            "digest": digest(req).hex(),
        }

    put_cmd(
        "C1",
        p,
        base_args,
        "doc.edit v1 by P on c0, MAIN, base {t0}, intent 1000, no merge, "
        "splices (0, 0, \"hi \") and (3, 2, \"é\")",
    )
    put_cmd("C2", actor("Q"), base_args, "C1 with author Q")
    put_cmd("C3", p, dict(base_args, merge=True), "C1 with merge set")
    put_cmd(
        "C4",
        p,
        dict(base_args, splices=[(0, 0, "hi "), (3, 2, "é")]),
        "C1 with the second text as e + U+0301 (no Unicode normalization)",
    )
    put_cmd(
        "C5",
        p,
        dict(base_args, splices=None, whole="hi éc\n"),
        "C1's base and intent with a whole-content input \"hi éc\\n\"",
    )

    # Local session proof: D2's key binds a session of R1.
    sk = Ed25519PrivateKey.from_private_bytes(bytes([0x05]) * 32)  # L0's D2 seed
    pk = sk.public_key().public_bytes(Encoding.Raw, PublicFormat.Raw)
    assert pk.hex() == l0["keys"]["D2"]
    challenge = bytes([0x11]) * 32
    msg = session_message(r1, challenge, pk)
    sig = sk.sign(TAG_LOCAL_SESSION + msg)
    Ed25519PublicKey.from_public_bytes(pk).verify(sig, TAG_LOCAL_SESSION + msg)
    # Domain separation: the same bytes do not verify as an op signature.
    try:
        Ed25519PublicKey.from_public_bytes(pk).verify(sig, B5_TAGS[1] + msg)
        raise AssertionError("session proof verified under TAG_OP_SIG")
    except Exception as e:  # cryptography raises InvalidSignature
        if isinstance(e, AssertionError):
            raise
    out["sessions"]["S1"] = {
        "note": "D2 binds a local session of R1, challenge 0x11 x 32",
        "key": pk.hex(),
        "challenge": challenge.hex(),
        "message": msg.hex(),
        "message_len": len(msg),
        "signature": sig.hex(),
    }

    # Sensitivity: every variant differs from its base case.
    e = out["signed_entries"]
    c = out["commands"]
    digests = [v["digest"] for v in list(e.values()) + list(c.values())]
    assert len(set(digests)) == len(digests), "two vectors share a digest"

    text = json.dumps(out, indent=1, sort_keys=True, ensure_ascii=True) + "\n"
    if check:
        with open(OUT) as f:
            published = f.read()
        if published != text:
            print("vectors.json differs from this script's output", file=sys.stderr)
            return 1
        print("vectors.json matches")
        return 0
    with open(OUT, "w") as f:
        f.write(text)
    print("wrote", os.path.relpath(OUT))
    return 0


if __name__ == "__main__":
    sys.exit(main())
