"""Run in delivery/ with python3 -B. No product, network, or external data needed."""
import os
from pathlib import Path
import re
import subprocess
import tempfile

import choices
import evidence
import relay


def proofs():
    with tempfile.TemporaryDirectory(dir=".") as scratch:
        dest = Path(scratch).resolve()
        flags = ["lean", "-DwarningAsError=true"]
        subprocess.run([*flags, "-o", dest / "Pairs.olean", "Pairs.lean"],
                       cwd="../continuation", check=True, stdout=subprocess.DEVNULL)
        count = 0
        for name in ("Trace.lean", "Relay.lean", "Evidence.lean", "Choice.lean"):
            src = Path(name).read_text()
            assert max(map(len, src.splitlines())) <= 100
            declared = sorted(re.findall(r"^theorem (\w+)", src, re.M))
            assert declared and declared == sorted(re.findall(r"^#print axioms (\w+)", src, re.M))
            assert not re.search(r"\b(sorry|admit|axiom|native_decide|unsafe)\b", src)
            result = subprocess.run([*flags, name], env=dict(os.environ, LEAN_PATH=str(dest)),
                                    capture_output=True, text=True)
            print(result.stdout, result.stderr, end="")
            result.check_returncode()
            assert result.stdout.count("axioms") == len(declared)
            for found in re.findall(r"axioms: \[([^]]+)\]", result.stdout):
                assert set(found.split(", ")) <= {"propext", "Classical.choice", "Quot.sound"}
            count += len(declared)
        print("checked declarations", count)


def controls():
    variants = [
        (evidence, "if not any(y != x", "if not any(y == x", "examples"),
        (evidence, "x | y for x", "x & y for x", "examples"),
        (evidence, "alt = {0}", "alt = set()", "examples"),
        (evidence, "x & ~have for x", "x & have for x", "examples"),
        (evidence, "menus = (frozenset(),)", "menus = (frozenset({0}),)", "examples"),
        (evidence, "updated[name].update(alt)", "updated[name].update(alt if not menus[name] "
                                                "else menus[name])", "examples"),
        (relay, "reached = mask & allowed", "reached = mask", "examples"),
        (relay, "bigger |= dest & allowed", "bigger |= dest", "examples"),
        (relay, "if live[x] & i:", "if raw[x] & i:", "examples"),
        (choices, "pool = maxima", "pool = 0", "examples"),
        (choices, "if not above[j] & ~pool", "if above[j] & pool", "examples"),
        (choices, "return pool | gains", "return pool", "examples"),
        (choices, "if v > 0 else add(deny)", "if v < 0 else add(deny)", "three"),
        (choices, "return add(both)", "return both", "three"),
        (choices, "there + 2", "here + 2", "three"),
        (choices, "lo | hi, hi, lo & hi", "lo | hi, lo, lo & hi", "three"),
    ]
    for module, old, new, entry in variants:
        path = Path(module.__file__)
        text = path.read_text()
        assert text.count(old) == 1, old
        namespace = {"__name__": "variant"}
        exec(compile(text.replace(old, new), path, "exec"), namespace)
        try:
            namespace[entry]()
        except AssertionError:
            continue
        raise AssertionError(("undetected change", old))
    print("negative controls", len(variants))


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    proofs()
    evidence.check()
    choices.two()
    choices.three()
    relay.check()
    controls()
