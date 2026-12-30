"""Reproduce the §2 fixtures using the B5 vector tool's Ed25519 implementation.

uv run --offline --no-project --with cryptography==44.0.0 python -B signatures.py
With --print, read VECTOR lines of the Rust test from stdin and print signed rows.
"""
from hashlib import sha256
from pathlib import Path
import sys

from cryptography.exceptions import InvalidSignature
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey


def signed(label, op_id, body_hex):
    body = bytes.fromhex(body_hex)
    assert len(body) <= 1_048_576
    assert sha256(b"deve-notebook.op-id\0" + body).hexdigest() == op_id
    byte = {"G": 1, "H": 1, "J": 1, "O": 1, "I": 3}.get(label, 2)
    key = Ed25519PrivateKey.from_private_bytes(bytes([byte]) * 32)
    public = key.public_key()
    width = 16 if body[:2] == b"\0\1" else {0: 17, 1: 33, 2: 1}[body[35]]
    offset = 35 + width + 32 * (body[34] == 2)
    assert body[offset:offset+32] == public.public_bytes_raw()
    message = b"deve-notebook.op-sig\0" + body
    signature = key.sign(message)
    public.verify(signature, message)
    try:
        public.verify(signature, message[:-1] + bytes([message[-1] ^ 1]))
    except InvalidSignature:
        return signature.hex()
    raise AssertionError("changed body verified")


if sys.argv[1:] == ["--print"]:
    for row in sys.stdin:
        if row.startswith("VECTOR "):
            fields = row.split()[1:4]
            print(*fields, signed(*fields))
else:
    path = Path(__file__).parent / "tests" / "rules2-vectors.txt"
    rows = path.read_text().splitlines()
    assert "".join(row.split()[0] for row in rows) == "GIDRFHUCETXJO"
    for row in rows:
        label, op_id, body, sig = row.split()
        assert sig == signed(label, op_id, body)
    print(f"{len(rows)} signatures verified, {len(rows)} changed bodies refused")
