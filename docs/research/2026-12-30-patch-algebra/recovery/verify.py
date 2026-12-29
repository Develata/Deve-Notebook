"""Recompute the answer counts, storage formulas and README size table."""
import csv
from pathlib import Path
from statistics import median

HERE = Path(__file__).resolve().parent
N, C = 4096, 2048


def audit():
    with (HERE / "measurements.csv").open(newline="") as f:
        samples = list(csv.DictReader(f))
    assert len(samples) == 45
    doc = (HERE / "README.md").read_text()
    for w in (1, 16, 256, 1024, 4096):
        d = N // w
        hits = sum(d - ((137*c + 71*k + 17*c*k + 31) % (d+1))
                   for k in range(w) for c in range(C))
        logical, allocated = [], []
        for name, bits in (("dense", 1), ("rank16", 16), ("packed", d.bit_length())):
            rows = [x for x in samples if x["layout"] == name and int(x["width"]) == w]
            assert sorted(x["trial"] for x in rows) == ["1", "2", "3"]
            length = N*(32+C//8) if name == "dense" else N*36+w*(4+C*bits//8)
            for x in rows:
                assert all(int(x[key]) == want for key, want in
                           (("logical", length), ("bits", bits), ("depth", d), ("yes", hits)))
                assert all(int(x[k]) > 0 for k in ("file", "allocated", "write_us", "verify_us", "rss"))
            logical.append(length)
            allocated.append(median(int(x["allocated"]) for x in rows))
        values = [w, d, *logical, allocated[0], allocated[2]]
        line = "| " + " | ".join(f"{n:,}" for n in values) + " |"
        assert doc.count(line) == 1, line
        print(line)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    audit()
