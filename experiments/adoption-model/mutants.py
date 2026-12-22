#!/usr/bin/env python3
"""Breaks the model on purpose, one rule at a time, and runs the tests.

A test that cannot fail shows nothing. Every mutant here is a wrong reading of
a rule, and some test must fail on it. Works on a copy of the package in a
temporary directory; the package itself is never changed.

Usage: mutants.py [name...]
"""

import pathlib
import re
import shutil
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
CRATES = HERE.parent.parent / "crates"

# name: (file, the text to replace, its replacement, the test file that must fail)
MUTANTS = {
    # Text order.
    "fugue-not-fuguemax": ("src/judge.rs", "(Reverse(place(self.origin(c).right)), self.char_key(c))", "self.char_key(c)", "agreement"),
    "right-origins-forward": ("src/judge.rs", "(Reverse(place(self.origin(c).right)), self.char_key(c))", "(place(self.origin(c).right), Reverse(self.char_key(c)))", "agreement"),
    "left-siblings-descend": ("src/judge.rs", "found.sort_by_key(|&c| self.char_key(c)),", "found.sort_by_key(|&c| Reverse(self.char_key(c))),", "agreement"),
    "tombstones-ignored": ("src/judge.rs", "let full = self.full_order(version, dag);\n        let left", "let full = visible.clone();\n        let left", "agreement"),
    # Undo.
    "undone-deletes-still-hide": ("src/judge.rs", "self.deletes_of(c, active).is_empty()", "self.deletes_of(c, s).is_empty()", "agreement"),
    "reverts-decided-last": ("src/judge.rs", "for c in s.iter().rev() {", "for c in s.iter() {", "agreement"),
    "undo-covers-concurrent-ops": ("src/judge.rs", "self.keyed(replay_past, *key)", "self.keyed(self.all(), *key)", "agreement"),
    "undo-covers-control-ops": ("src/judge.rs", "s.filter(|o| self.op(o).is_primary() && self.op(o).key() == key)", "s.filter(|o| self.op(o).key() == key)", "agreement"),
    # Tree.
    "moves-by-id-only": ("src/judge.rs", "(self.derived[i].lamport, self.op(i).id)", "self.op(i).id", "agreement"),
    "cycles-allowed": ("src/judge.rs", "if !is_within(&tree, *parent, node) {", "if *parent != node {", "agreement"),
    "nodes-known-from-anywhere": ("src/judge.rs", "check_move(self, *child, *parent, replay_past)?", "check_move(self, *child, *parent, self.all())?", "agreement"),
}


def run(name, target):
    file, old, new, test = MUTANTS[name]
    with tempfile.TemporaryDirectory() as tmp:
        copy = pathlib.Path(tmp) / "adoption-model"
        shutil.copytree(HERE, copy, ignore=shutil.ignore_patterns("target", "__pycache__"))
        manifest = copy / "Cargo.toml"
        manifest.write_text(manifest.read_text().replace("../../crates", str(CRATES)))
        path = copy / file
        source = path.read_text()
        assert source.count(old) == 1, f"{name}: the text to replace occurs {source.count(old)} times"
        path.write_text(source.replace(old, new))
        command = ["cargo", "test", "--locked", "--offline", "--test", test, "--target-dir", str(target), "--", "--test-threads=4"]
        try:
            done = subprocess.run(command, cwd=copy, capture_output=True, text=True, timeout=300)
        except subprocess.TimeoutExpired:
            return "caught: no end within 300 s"
    if "could not compile" in done.stderr:
        sys.exit(f"{name} does not compile:\n{done.stderr[-3000:]}")
    failed = re.findall(r"^test (\S+) \.\.\. FAILED", done.stdout, re.M)
    return f"caught by {', '.join(sorted(failed))}" if failed else "NOT CAUGHT"


def main():
    names = sys.argv[1:] or list(MUTANTS)
    # Kept between runs, inside the ignored target directory.
    target = HERE / "target" / "mutants"
    missed = 0
    for name in names:
        verdict = run(name, target)
        missed += verdict == "NOT CAUGHT"
        print(f"{name}: {verdict}", flush=True)
    sys.exit(f"{missed} of {len(names)} mutants were not caught" if missed else 0)


if __name__ == "__main__":
    main()
