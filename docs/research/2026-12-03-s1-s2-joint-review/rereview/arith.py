"""Recompute D50's byte arithmetic from B5's layout and the B5 fixtures.
Usage: python3 -I arith.py <repo>/docs/research/2026-11-24-b5-vectors/vectors.json
Every line printed is cited in the re-review."""
import json, sys, base64, math

v = json.load(open(sys.argv[1]))
ops = v["ops"]

def parse_envelope(b):
    """B5 §A.3: rules u16, repo 32, target u8 (+32 if Doc), branch 16, signer 32,
    author 32, grant option<32>, intent 16, parents set, auth_deps set, payload kind u8."""
    i = 0
    rules = int.from_bytes(b[i:i+2], "big"); i += 2
    i += 32
    tgt = b[i]; i += 1
    if tgt == 2: i += 32
    i += 16 + 32 + 32
    g = b[i]; i += 1
    if g == 1: i += 32
    i += 16
    np_ = int.from_bytes(b[i:i+4], "big"); i += 4 + 32*np_
    na = int.from_bytes(b[i:i+4], "big"); i += 4 + 32*na
    kind = b[i]; i += 1
    return dict(rules=rules, target=tgt, parents=np_, auth_deps=na, kind=kind, payload_off=i)

for name in ["t0", "r1", "g1"]:
    if name not in ops:
        print(f"{name}: not in fixture 'ops'"); continue
    o = ops[name]; b = bytes.fromhex(o["body"])
    e = parse_envelope(b)
    print(f"{name}: body_len={len(b)} (fixture says {o['body_len']}), kind=0x{e['kind']:02x}, parents={e['parents']}, auth_deps={e['auth_deps']}")
    if e["kind"] == 0x01:
        pos = int.from_bytes(b[e['payload_off']:e['payload_off']+4], "big")
        tl = int.from_bytes(b[e['payload_off']+4:e['payload_off']+8], "big")
        fixed = len(b) - tl - 32*(e['parents']+e['auth_deps'])
        print(f"  Insert: pos={pos}, text_bytes={tl}, fixed part = body - text - 32*(parents+auth_deps) = {fixed}")
        print(f"  t0 with text replaced by 1,048,331 'a': body = {len(b) - tl + 1048331} (B5 line 687 says 1,048,576)")

# Insert fixed size from the field widths alone (Doc target, grant Some, two empty sets)
fixed_insert = 2 + 32 + (1+32) + 16 + 32 + 32 + (1+32) + 16 + 4 + 4 + 1 + 4 + 4
print(f"Insert fixed part from B5 §A.3/§A.6 widths: {fixed_insert}")
fixed_rev = 2 + 32 + 1 + 16 + 32 + 32 + 1 + 16 + 4 + 4 + 1 + 32 + 1
print(f"Revocation fixed part (no deps): {fixed_rev}; with one dep: {fixed_rev+32}")

MiB = 1 << 20
LIMIT = 16 * MiB
# Signed entry request (S2 §1.4): version u16, repo 32, form u8, frames list<blob> (u32 count)
req_overhead = 2 + 32 + 1 + 4
print(f"signed-entry request overhead: {req_overhead}")
r1_frame = 4 + ops['r1']['body_len'] + 64
r1_item = 4 + r1_frame
nmax = (LIMIT - req_overhead) // r1_item
print(f"r1 frame={r1_frame}, list<blob> item={r1_item}; max revocations per 16 MiB entry = {nmax}; "
      f"{nmax} -> {req_overhead + nmax*r1_item} bytes, {nmax+1} -> {req_overhead + (nmax+1)*r1_item} bytes (limit {LIMIT})")

g1_frame = 4 + ops['g1']['body_len'] + 64
n = 45000
print(f"g1 frame={g1_frame}; 45,000 copies -> request {req_overhead + n*(4+g1_frame)} bytes; hex OpIds {n*64} bytes; "
      f"op pages of 1,024 = {math.ceil(n/1024)}")

# Frontier registration: u32 count || OpId[count] <= 16 MiB
hmax = (LIMIT - 4) // 32
print(f"registration: max heads = {hmax}; {hmax} -> {4+32*hmax} bytes; {hmax+1} -> {4+32*(hmax+1)} bytes")

# JSON array of 40,000 hex OpIds
n = 40000
arr = 2 + n*66 + (n-1)
print(f"JSON array of 40,000 hex OpIds = {arr} bytes; heads in 2 MiB alone = {(2*MiB - 2 + 1)//67}")

# Inline receipt bound
b64 = len(base64.b64encode(b"\0"*65536))
print(f"base64 of 65,536 bytes = {b64}")
for shape in ['{"op_id":"%s","flag":"duplicate"},', '{"op":"%s","new":false},', '["%s","duplicate"],']:
    s = shape % ("0"*64)
    print(f"  inline op JSON shape {shape[:20]}... = {len(s)} bytes; x1,024 = {1024*len(s)}")
print(f"1,024 x 100 + base64(64 KiB) = {102400 + b64} <= 256 KiB ({256*1024})")

# Chunk capacity per Insert, for a few dependency counts
for deps in (1, 2, 3, 100):
    print(f"Insert chunk text capacity with {deps} deps = {MiB - fixed_insert - 32*deps} bytes")
