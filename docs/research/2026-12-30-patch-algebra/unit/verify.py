"""Run in this directory with python3 -B. Only the Lean standard library is needed."""
from pathlib import Path
import re
import subprocess

import roots
import routes


def proofs():
    count = 0
    for name in ("Basis.lean", "Transfer.lean"):
        src = Path(name).read_text()
        assert max(map(len, src.splitlines())) <= 100
        declared = sorted(re.findall(r"^theorem (\w+)", src, re.M))
        assert declared and declared == sorted(re.findall(r"^#print axioms (\w+)", src, re.M))
        assert not re.search(r"\b(sorry|admit|axiom|native_decide|unsafe)\b", src)
        result = subprocess.run(["lean", "-DwarningAsError=true", name],
                                capture_output=True, text=True)
        print(result.stdout, result.stderr, end="")
        result.check_returncode()
        assert result.stdout.count("axioms") == len(declared)
        assert "sorryAx" not in result.stdout
        for found in re.findall(r"axioms: \[([^]]+)\]", result.stdout):
            assert set(found.split(", ")) <= {"propext", "Classical.choice", "Quot.sound"}
        count += len(declared)
    print("checked declarations", count)


def controls():
    variants = [
        (roots, " - given", "", "run"),
        (roots, "if y in ideal and y != x", "if y in ideal", "run"),
        (roots, "forced | first | second", "forced | first", "run"),
        (roots, "or x in v", "or x not in v", "run"),
        (routes, "D = tuple(map(bits, DATA))", "D = tuple(bits(x + y) "
         "for x, y in zip(DATA, MORE))", "versions"),
        (routes, "if len({LINES[i]", "if False and len({LINES[i]", "versions"),
        (routes, '"D": "B"', '"D": "A"', "versions"),
        (routes, ' "J": "G",', "", "versions"),
        (routes, "if L[i] & ~accepted", "if D[i] & ~accepted", "routes"),
        (routes, "current = accepted", "return accepted", "routes"),
    ]
    for module, old, new, entry in variants:
        path = Path(module.__file__)
        src = path.read_text()
        assert src.count(old) == 1, old
        namespace = {"__name__": "variant"}
        exec(compile(src.replace(old, new), path, "exec"), namespace)
        try:
            namespace[entry]()
        except AssertionError:
            continue
        raise AssertionError(f"missed change in {path} at {old}")
    print("caught negative controls", len(variants))


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    proofs()
    roots.run()
    routes.versions()
    routes.routes()
    controls()
