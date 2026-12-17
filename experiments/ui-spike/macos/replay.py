"""Differential test only. Historical v4 records have identical key/frame fields."""
import hashlib
import json
from pathlib import Path

from analyze import check, pair, stats

ROOT = Path.home() / "gitclone/StickyMD/dist/evidence/mac-vm-2026-11-14/planb-final3-b2b9aea"
hashes = {p: h for h, p in (row.split(None, 1) for row in (ROOT/"SHA256SUMS").read_text().splitlines())}


def compare(samples, expected):
    observed = stats(samples)
    for name in ("queue", "wait", "draw", "total"):
        check(expected[name]["count"] == len(samples), name)
        for key, value in zip(("p50_ms", "p95_ms", "p99_ms", "max_ms"), observed[name]):
            check(abs(expected[name][key]-value) <= 0.000500001, name + key)


for folder in ("latency-ab", "latency-ba"):
    manifest = (ROOT/folder/"mac-latency.json").read_bytes()
    digest = hashlib.sha256(manifest).hexdigest()
    check(digest == hashes[f"./{folder}/mac-latency.json"], "manifest")
    data = json.loads(manifest)
    pooled = {}
    runs = 0
    for r in data["runs"]:
        if r["presenter"] is None:  # v3 softbuffer outside the scope of this parser
            continue
        raw = (ROOT/folder/r["raw"]["path"]).read_bytes()
        check(hashlib.sha256(raw).hexdigest() == r["raw"]["sha256"], "raw")
        w, t, header, body = raw.decode().split("\n", 3)
        check(header == "stickymd-input-latency 4", header)
        body = body.partition("\n\nstderr:\n")[0]
        case = "idle" if r["case"].endswith("idle") else "typing"
        samples, meta = pair("stickymd-input-latency 5\n"+body, w+"\n"+t, case, r["injected"])
        check(meta["clock_offset_ns"] == r["clock_offset_ns"], "offset")
        compare(samples, r["stages"])
        pooled.setdefault((r["app"], r["case"]), []).extend(samples)
        runs += 1
    check(runs == 12 and len(pooled) == 4, "unexpected coverage")
    for r in data["pooled"]:
        key = (r["app"], r["case"])
        if key in pooled:
            compare(pooled[key], r["stages"])
    print(folder, digest, "historical v4 only", runs, "runs", sum(map(len, pooled.values())),
          "keys, 4 pooled groups, all clocks and percentiles matched")
