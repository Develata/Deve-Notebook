"""An encoder for S1 §3's RequestRecord, request_chunks and detail tags (D50, r2),
written from S1 §3 alone. It checks that the record layout decodes uniquely, and
shows where two faithful readings of r2 write different permanent bytes.
Every line printed is cited in the re-review."""
import hashlib, struct

def u8(x): return struct.pack(">B", x)
def u16(x): return struct.pack(">H", x)
def u32(x): return struct.pack(">I", x)
def u64(x): return struct.pack(">Q", x)
def s(x): b = x.encode(); return u32(len(b)) + b          # B5 str
def opt(x): return u8(0) if x is None else u8(1) + x      # B5 option
def seq(items): return u64(len(items)) + b"".join(items)  # S1 §3 Seq<T>: u64 count
def Id(tag): return hashlib.sha256(tag.encode()).digest()
def h(b): return hashlib.sha256(b).hexdigest()[:16]

# ---- RequestRecord (S1 §3), decodable? ----
def rec_committed(digest, form, op_count, tag, dbytes, received):
    return u8(1) + digest + u8(form) + u8(1) + u64(op_count) + u16(tag) + u64(dbytes) + u64(received)
def rec_rejected(digest, form, code, failing, tag, dbytes, received):
    f = None if failing is None else u32(failing[0]) + opt(failing[1])
    return u8(1) + digest + u8(form) + u8(2) + s(code) + opt(f) + u16(tag) + u64(dbytes) + u64(received)
def rec_waiting(digest, form, received):
    return u8(1) + digest + u8(form) + u8(3) + u64(received)

def decode(b):
    i = 0
    assert b[i] == 1; i += 1
    digest = b[i:i+32]; i += 32
    form = b[i]; i += 1
    state = b[i]; i += 1
    out = dict(form=form, state=state)
    if state == 1:
        out["op_count"], out["tag"], out["dbytes"] = struct.unpack(">QHQ", b[i:i+18]); i += 18
    elif state == 2:
        n = struct.unpack(">I", b[i:i+4])[0]; i += 4
        out["code"] = b[i:i+n].decode(); i += n
        if b[i] == 1:
            i += 1; idx = struct.unpack(">I", b[i:i+4])[0]; i += 4
            if b[i] == 1: i += 1; op = b[i:i+32]; i += 32
            else: i += 1; op = None
            out["failing"] = (idx, op is not None)
        else:
            i += 1
        out["tag"], out["dbytes"] = struct.unpack(">HQ", b[i:i+10]); i += 10
    out["received"] = struct.unpack(">Q", b[i:i+8])[0]; i += 8
    assert i == len(b), "trailing bytes"
    return out

d = Id("digest")
for r in [rec_committed(d, 1, 3, 0x0003, 70, 1_700_000_000_000),
          rec_rejected(d, 2, "Unauthorized:Revoked", (0, Id("op")), 0x0000, 0, 1),
          rec_rejected(d, 1, "BaseConflict", None, 0x0010, 900, 2),
          rec_waiting(d, 2, 3)]:
    print(f"record {len(r):3d} bytes decodes to {decode(r)}")

# ---- receipt fingerprint (S2 §1.5): SHA-256(record value ‖ section-1 payloads ‖ section-2 payloads) ----
ops = [Id(f"op{i}") + u8(1) for i in range(1500)]
pages1 = [b"".join(ops[p*1024:(p+1)*1024]) for p in range(2)]
detail = bytes(70000)
pages2 = [detail[p*65536:(p+1)*65536] for p in range(2)]
rec = rec_committed(d, 1, 1500, 0x0004, len(detail), 5)
fp = hashlib.sha256(rec + b"".join(pages1) + b"".join(pages2)).hexdigest()
print(f"1,500 ops -> section-1 pages {len(pages1)} ({[len(p)//33 for p in pages1]} entries); 70,000-byte detail -> section-2 pages {[len(p) for p in pages2]}; fingerprint {fp[:16]}")

# ---- Ambiguity 1: Hunk anchors, on S2 §2.7's own example ----
# B = a🙂bc (one insert op "base", offsets 0..3), delete [1,3) = 🙂b. C = Qa🙂Xbc.
base, X = Id("base"), Id("X")
def anchor_char(op, off): return u8(1) + op + u32(off)
def run(op, off, ln): return op + u32(off) + u32(ln)
def hunk(left, right):
    return (u32(0) + u8(1) + u32(1) + u32(3) + u32(2) + u32(2) + left + right
            + seq([u32(2) + u32(3) + seq([run(base, 1, 1)]), u32(4) + u32(5) + seq([run(base, 2, 1)])])
            + seq([u32(3) + u32(4) + seq([run(X, 0, 1)])])
            + seq([]) + seq([]))
hA = hunk(anchor_char(base, 1), anchor_char(base, 2))   # anchors of the failing gap [2,2): 🙂 and b
hB = hunk(anchor_char(base, 0), anchor_char(base, 3))   # anchors on each side of the target run in C: a and c
print(f"Hunk, anchors = the failing range's neighbours: {len(hA)} bytes, sha {h(hA)}")
print(f"Hunk, anchors = the run's outer neighbours:     {len(hB)} bytes, sha {h(hB)}; equal: {hA == hB}")

# ---- Ambiguity 2: tag 0x0004, --merge overlaps ----
# B = abcde, delete [1,4) = bcd under --merge. In C, X was inserted between b and c, and c was deleted.
def ov(i, lo, hi, r): return u32(i) + u32(lo) + u32(hi) + u8(r)
v1 = seq([ov(0, 2, 2, 1), ov(0, 2, 3, 1)])   # gap then missing char, both RunBroken
v2 = seq([ov(0, 2, 3, 1), ov(0, 2, 2, 1)])   # same entries, the other order: "by splice_index, then lo" ties
v3 = seq([ov(0, 2, 2, 2), ov(0, 2, 3, 1)])   # the intrusion read as GapBroken
v4 = seq([ov(0, 2, 3, 1)])                   # one merged affected range
for name, v in [("gap,missing RunBroken", v1), ("missing,gap (tie order)", v2), ("gap as GapBroken", v3), ("merged [2,3)", v4)]:
    print(f"0x0004 {name:26s}: {len(v)} bytes, sha {h(v)}")

# ---- Ambiguity 3: the stored code string of an S2 code with a sub-code ----
for code in ["NodeChanged{name}", "NodeChanged:name", "NodeChanged"]:
    r = rec_rejected(d, 1, code, None, 0x0012, 81, 9)
    print(f"record with code {code!r:22s}: {len(r)} bytes, sha {h(r)}")

# ---- Ambiguity 4: tag 0x0013's grant list and reason ----
gR, gE, gO = Id("revoked-grant"), Id("expired-grant"), Id("other-author-grant")
rv = Id("revocation")
def g(gid, exp, revs): return gid + opt(None if exp is None else u64(exp)) + seq(sorted(revs))
cands = sorted([g(gR, None, [rv]), g(gE, 100, [])])
allg = sorted(cands + [g(gO, None, [])])
for name, v in [("Revoked, the two candidates", u8(1) + seq(cands)),
                ("LeaseExpired, the two candidates", u8(2) + seq(cands)),
                ("Revoked, every host-key grant", u8(1) + seq(allg))]:
    print(f"0x0013 {name:34s}: {len(v)} bytes, sha {h(v)}")
