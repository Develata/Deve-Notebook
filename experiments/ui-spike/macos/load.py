"""Independent host sampler. Use gate() immediately before each recorded round."""
import math
import os
import sys
import time
from pathlib import Path

LOG = Path(__file__).resolve().parents[1] / "results/raw/host-load.tsv"


def gate(now, lines):
    last = now
    for line in reversed(lines):
        stamp, one, *_ = map(float, line.split())
        if not (0 <= last - stamp <= 4) or not math.isfinite(one) or not 0 <= one < 4:
            return False
        if now - stamp >= 120:
            return True
        last = stamp
    return False


if __name__ == "__main__":
    if sys.argv[1:] == ["check"]:
        sys.exit(0 if gate(time.time(), LOG.read_text().splitlines()) else 1)
    with LOG.open("a", buffering=1) as f:
        for _ in range(3600):
            print(time.time(), *os.getloadavg(), sep="\t", file=f)
            time.sleep(2)
