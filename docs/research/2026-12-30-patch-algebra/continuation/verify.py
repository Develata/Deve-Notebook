"""Run from this directory. Writes only a temporary Lean dependency."""
import os
import re
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

import moves
import narrow
import refine
import support
import together


def lean():
    with TemporaryDirectory(dir=".") as scratch:
        dest = Path(scratch).resolve()
        flags = ["lean", "-DwarningAsError=true"]
        subprocess.run([*flags, "-o", dest / "Reduction.olean", "Reduction.lean"],
                       cwd="../reduction", check=True, stdout=subprocess.DEVNULL)
        count = 0
        for file in ("Narrow.lean", "Refine.lean", "Tree.lean", "Pairs.lean"):
            source = Path(file).read_text()
            declared = sorted(re.findall(r"^theorem (\w+)", source, re.M))
            assert declared and declared == sorted(re.findall(r"^#print axioms (\w+)", source, re.M))
            assert not re.search(r"\b(sorry|admit|axiom|native_decide|unsafe)\b", source)
            report = subprocess.run([*flags, file], env=dict(os.environ, LEAN_PATH=str(dest)),
                                    capture_output=True, text=True)
            print(report.stdout, report.stderr, end="")
            report.check_returncode()
            assert report.stdout.count("axioms") == len(declared)
            for found in re.findall(r"axioms: \[([^]]+)\]", report.stdout):
                assert set(found.split(", ")) <= {"propext", "Classical.choice", "Quot.sound"}
            count += len(declared)
        print("Lean declarations", count)


VARIANTS = (
    (narrow, "selected &= ~dag[x]", "selected &= ~(1 << x)", "examples"),
    (narrow, "late & top", "late & deletes", "check"),
    (refine, "free &= ~names", "free &= free", "examples"),
    (refine, "elif scanned(g, outputs, row) >> x & 1:", "else:", "examples"),
    (refine, "q & free & ~live", "q & free", "examples"),
    (refine, "if lower & bit or ((upper & bit) and read(bit)):", "if read(bit):", "check"),
    (moves, "if y not in subtree:", "if y != x:", "examples"),
    (moves, "reach[x] |= 1 << y", "reach[x] = (1 << x) | (1 << y)", "check"),
    (support, "pool = mixed", "pool = 0", "twice"),
    (support, "if literal > 0:", "if literal < 0:", "three"),
    (support, "zip(group, group[1:] + group[:1])", "zip(group, group[1:])", "three"),
    (together, "int(\"b\" in target)", "int(\"a\" in target)", "examples"),
    (together, "need = max(OWN", "need = min(OWN", "examples"),
    (together, "components(log)", "components(log[:1])", "examples"),
    (together, "if stop == i:", "if stop == i:\n                db.commit()", "check"),
)


def negatives():
    for module, old, new, test in VARIANTS:
        path = Path(module.__file__)
        raw = path.read_text()
        if raw.count(old) != 1:
            raise ValueError(old)
        scope = {"__name__": "mutant"}
        exec(compile(raw.replace(old, new), path, "exec"), scope)
        try:
            scope[test]()
        except AssertionError:
            print("caught", module.__name__, test, old)
        else:
            raise AssertionError(f"survived {old}")


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    lean()
    narrow.examples()
    narrow.check()
    refine.check()
    moves.examples()
    moves.check()
    support.twice()
    support.three()
    together.check()
    negatives()
