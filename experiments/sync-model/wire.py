"""Print independent post-Open spelling vectors and compare the model limits."""
import base64
import json
import hashlib
import struct
from transcripts import digest, mask

from turns import MESSAGE, PAGE, PART, max_payload, base64_size
from live import Window
from exchange import Stop


def blob(n):
    return base64.b64encode(bytes(n)).decode()


def encode(method, **fields):
    params = dict(binding="01" * 32)
    if method not in ("Stop", "Abort"):
        params.update(lane="dialler")
    if method not in ("Credit", "Abort", "Stop"):
        params.update(m="2")
    params.update(fields)
    text = json.dumps(dict(jsonrpc="2.0", method=method, params=params), separators=(",", ":"))
    assert len(text) <= max_payload() == 108632 <= MESSAGE
    return text.encode('ascii')


def emit(method, **fields):
    print(encode(method, **fields).decode('ascii'))


def course():
    # Reference the same byte rule for a W-byte page expanded by base64.
    window = Window(PAGE)
    delayed = Window(PAGE)
    for i in range(PAGE // PART):
        data = encode("Part", m=str(i + 1), page="0", index=str(i), bytes=blob(PART))
        assert base64_size(PART) < len(data) <= base64_size(PART) + 4096
        try:
            delayed.send(data)
        except Stop:
            assert i >= 23
        m = window.send(data)
        window.consume(m)
        window.consume(m)
        assert window.used == 0 and i + 1 == m
    assert window.sent == 32 and delayed.sent == 23


if __name__ == "__main__":
    course()
    pos = dict(generation=blob(16), number="3", prefix="02" * 32)
    key = "03" * 32
    emit("Hello", repo=key, versions=mask([i in (1, 9, 65535) for i in range(65536)]), message=MESSAGE, part=PART, window=PAGE, items=256)
    emit("Cut", position=pos, heads="1")
    emit("Diff", reply="1", mask=blob(32))
    emit("Dir", targets="1", heads="1")
    emit("Heads", target=blob(33), total="1", offset="0", ids=[key])
    emit("Probe", round="0", total="1", offset="0", ids=[key])
    emit("Have", reply="1", mask="AQ==")
    emit("Boundary", rounds="1", probes="1")
    emit("Hint", reply="1", summary="exact")
    salt = bytes(range(16))
    words = struct.unpack(">8I", hashlib.sha256(salt + bytes.fromhex(key)).digest())
    positions = [w % 16 for w in words[:7]]
    emit("Hint", reply="1", summary=dict(bloom=dict(salt=base64.b64encode(salt).decode(), count="1",
         bitmap=mask([i in positions for i in range(16)]), exceptions=dict(list=[key]))))
    emit("Plan", position=pos, pages="1", slots="1", bytes="70", skipped_versions=blob(8192))
    emit("Queued", reply="1", index="0")
    emit("Ready", reply="1", index="0")
    emit("Page", index="0", mode="exact", slots=[dict(id=key, length=70, received=str(2**64-1)),
         dict(id="04"*32, length=70)])
    emit("Want", reply="1", mask="AQ==")
    emit("Part", page="0", index="0", bytes=blob(70))
    emit("Recorded", reply="1", page="0")
    emit("Deferred", reply="1", page="0", mask="AQ==")
    emit("End", pages="1", slots="1")
    emit("Done", reply="1", position=pos, states="AQ==", head_gap=False)
    emit("Incomplete", reply="1", position=pos)
    emit("Credit", through="1")
    emit("Stop")
    emit("Abort", code="Protocol")
    heads = [i.to_bytes(32, "big") for i in range(257)]
    target = b"\2" + bytes.fromhex(key)
    emit("Cut", position=pos, heads="257",
         digests=[digest(i, [(target, heads)] if i == 3 else []) for i in range(256)])
