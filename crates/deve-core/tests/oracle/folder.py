"""Stream bounded reference cases to the folder's Rust tests. No generated files."""
import importlib.util
import itertools
import json
from pathlib import Path
import random
import signal
import sys

RESEARCH = Path(__file__).resolve().parents[4] / "docs/research"


def model(folder, name):
    spec = importlib.util.spec_from_file_location(name, RESEARCH / folder / (name + ".py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def send(*fields):
    print(json.dumps(fields, separators=(",", ":")))


def lines():
    d = model("2026-12-24-projection-diff", "diffs")

    def vector(label, a, b, whole=True, work=d.W_MAX):
        budget = d.Budget(work)
        edits = d.lines(a, b, budget, whole=whole)
        assert d.v1.replay(a, edits) == b
        send(label, a, b, whole, work, budget.used, budget.fell, budget.breaks, edits)

    rng = random.Random(73)
    for i in range(1500):
        a, b = ("".join(rng.choices("abc \t\n\r\r\n文😀\x00", k=rng.randrange(70))) for _ in range(2))
        vector(str(i), a, b, i % 2 == 0, rng.choice([20, 300, d.W_MAX]))
    runs = ["".join(x) for i in range(5) for x in itertools.product("\r\n", repeat=i)]
    for x, y in itertools.product(runs, repeat=2):
        vector("two runs", "甲" + x + "乙", "甲" + y + "乙")
    for i in range(1500):
        words = rng.choices(["x", "yy", " ", "\u2028", "图", ""], k=6)
        a, b = ("".join(w + rng.choice(runs) for w in words) for _ in range(2))
        vector("mixed", a, b, i % 2 == 0)
    for name, make in d.CASES.items():
        doc = make(random.Random(1))
        vector(name, doc.old, doc.text)


if __name__ == "__main__":
    if hasattr(signal, "alarm"):
        signal.alarm(60)
    {"lines": lines}[sys.argv[1]]()
