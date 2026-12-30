"""Check each failure channel with a single in-memory substitution."""
from importlib import import_module
from pathlib import Path


VARIANTS = [
    ("check", "forget other targets", "seen = g[x]", "seen = 1 << y", "controls"),
    ("check", "count edges", "size = 2", "size = 1", "shortest_tests"),
    ("check", "ignore author", "author = \"AABA\"", "author = \"AAAA\"", "controls"),
    ("check", "observe all deletes", "keep(silent, deletes)", "keep(g, deletes)", "characters"),
    ("cones", "cross a blocked node", "for v in bits(available):", "for v in range(len(g)):", "exhaustive"),
    ("cones", "skip projection", "results[c & other]", "(c & other)", "exhaustive"),
    ("intents", "forget fresh address", "if s & 32 else 0", "if False else 0", "check"),
    ("intents", "split an old key", "hit | (group & 1)", "hit", "check"),
    ("signs", "count chorded paths", "bits(g[x] & ~forbidden)", "bits(g[x])", "joint"),
    ("check", "ignore receipt actor", "edge(actor, writer, level) for", "level for", "receipts"),
    ("check", "use signer for author", "need = receipt_level(actor, own)", "need = receipt_level(signer, own)", "receipts"),
    ("menu", "forget overlapping names", "if not q & pressed", "if q != pressed or not q", "examples"),
    ("menu", "drop order constraints", "if x != y and x & y == x", "if False", "examples"),
    ("intents", "ignore the insertion horizon", "and (free & 1))", "and True)", "fixed_horizon"),
]


def verify():
    clean = set()
    for module, label, source, target, test in VARIANTS:
        if (module, test) not in clean:
            getattr(import_module(module), test)()
            clean.add((module, test))
        path = Path(__file__).with_name(module + ".py")
        raw = path.read_text()
        if raw.count(source) != 1:
            raise ValueError(f"ambiguous or obsolete substitution for {label}")
        scope = {"__name__": "candidate"}
        exec(compile(raw.replace(source, target), path, "exec"), scope)
        try:
            scope[test]()
        except AssertionError as err:
            print(f"{label} caught", str(err)[:70])
        else:
            raise AssertionError(f"{test} missed {label}")


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    verify()
