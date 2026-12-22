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
    "undo-covers-what-the-replica-holds": ("src/judge.rs", "_ => undone |= self.covers(c),", "Kind::Undo { key } => undone |= self.keyed(s, *key),\n                _ => {}", "agreement"),
    # Tree.
    "moves-by-id-only": ("src/judge.rs", "moves.sort_by_key(|&i| (self.derived[i].lamport, self.op(i).id));", "moves.sort_by_key(|&i| self.op(i).id);", "agreement"),
    "cycles-allowed": ("src/judge.rs", "if !is_within(&tree, *parent, node) {", "if *parent != node {", "agreement"),
    "nodes-known-from-anywhere": ("src/judge.rs", "check_move(self, *child, *parent, replay_past)?", "check_move(self, *child, *parent, self.all())?", "agreement"),
    # Receipts and views.
    "receipts-need-no-closure": ("src/judge.rs", "if set.iter().all(closed) {", "if set.iter().all(closed) || !set.is_empty() {", "controls"),
    "receipts-adopt-the-past": ("src/judge.rs", "Ok(set)\n", "Ok(self.closure(set).filter(on_source))\n", "controls"),
    "adoption-needs-no-undo-level": ("src/rights.rs", "Caps::ADOPT.and(highest_edge(h, op.author, reaching))", "Caps::ADOPT.and(highest_edge(h, op.author, reaching - reaching))", "controls"),
    # Status and detectors.
    "declined-without-a-receipt": ("src/review.rs", "if !adopted {", "if !adopted && self.live_declines(p, v).is_empty() {", "controls"),
    "controls-report-disputes": ("src/review.rs", "Self::R1 | Self::R2 => false,", "Self::R1 => false,\n            Self::R2 => true,", "controls"),
    # Properties.
    "p3-counts-every-reviewer-as-a-witness": ("src/properties.rs", "approving.filter(|z| self.t.h.past(z).has(m))", "approving.filter(|z| z != m)", "controls"),
    "p4-ignores-how-often": ("src/properties.rs", "if times != usize::from(!hidden) {", "if (times > 0) == hidden {", "controls"),
    "p4-ignores-copies": ("src/properties.rs", "self.t.h.op(i).is_primary() && self.t.role(i) == Role::Agent;", "self.t.h.op(i).is_primary() && self.t.h.op(i).author == AGENT;", "controls"),
    "p7-compares-the-signed-op-with-itself": ("src/properties.rs", "signed.filter(|&z| self.main != self.t.h.main(self.t.h.past_plus(z)))", "signed.filter(|&z| self.t.h.main(self.t.h.past_plus(z)) != self.t.h.main(self.t.h.past(z).with(z)))", "controls"),
    "p9-counts-copies-on-main": ("src/properties.rs", "order.retain(|c| self.t.h.op(c.op).branch == branch);", "order.retain(|c| self.v.has(c.op) && self.t.h.op(c.op).branch.0 <= branch.0);", "controls"),
}


def run(file, old, new, test, target):
    """The tests that fail once `old` is `new`. With `old == new`, the
    baseline."""
    with tempfile.TemporaryDirectory() as tmp:
        copy = pathlib.Path(tmp) / "adoption-model"
        shutil.copytree(HERE, copy, ignore=shutil.ignore_patterns("target", "__pycache__"))
        manifest = copy / "Cargo.toml"
        manifest.write_text(manifest.read_text().replace("../../crates", str(CRATES)))
        path = copy / file
        source = path.read_text()
        assert source.count(old) == 1, f"{old!r} occurs {source.count(old)} times in {file}"
        path.write_text(source.replace(old, new))
        command = ["cargo", "test", "--locked", "--offline", "--test", test, "--target-dir", str(target), "--", "--test-threads=4"]
        try:
            done = subprocess.run(command, cwd=copy, capture_output=True, text=True, timeout=300)
        except subprocess.TimeoutExpired:
            return ["no end within 300 s"]
    if "could not compile" in done.stderr:
        sys.exit(f"{new!r} does not compile:\n{done.stderr[-3000:]}")
    if done.returncode == 0:
        return []
    return sorted(re.findall(r"^test (\S+) \.\.\. FAILED", done.stdout, re.M)) or ["no test ran"]


def main():
    names = sys.argv[1:] or list(MUTANTS)
    # Kept between runs, inside the ignored target directory.
    target = HERE / "target" / "mutants"
    # A mutant is caught only by a test that passes without it.
    for test in sorted({MUTANTS[name][3] for name in names}):
        failed = run("src/lib.rs", "pub mod judge;", "pub mod judge;", test, target)
        if failed:
            sys.exit(f"{test} fails without a mutant: {', '.join(failed)}")
    missed = 0
    for name in names:
        failed = run(*MUTANTS[name], target)
        missed += not failed
        print(f"{name}: {'caught by ' + ', '.join(failed) if failed else 'NOT CAUGHT'}", flush=True)
    sys.exit(f"{missed} of {len(names)} mutants were not caught" if missed else 0)


if __name__ == "__main__":
    main()
