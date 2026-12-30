#!/usr/bin/env python3
"""Breaks the model on purpose, one rule at a time, and runs the tests.

A test that cannot fail shows nothing. Every mutant here is a wrong reading of
a rule, and some test must fail on it. Works on a copy of the package in a
temporary directory; the package itself is never changed. The build goes with
the run: only what is printed stays, so save it.

Usage: mutants.py [name...]
"""

import os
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
    "undone-deletes-still-hide": ("src/judge.rs", "self.deletes_of(c, active, state).is_empty()", "self.deletes_of(c, s, state).is_empty()", "agreement"),
    "reverts-decided-last": ("src/judge.rs", "for c in s.iter().rev() {", "for c in s.iter() {", "agreement"),
    "undo-covers-concurrent-ops": ("src/judge.rs", "derived.covers = self.keyed(replay_past, *key)", "derived.covers = self.keyed(self.all(), *key)", "agreement"),
    "undo-covers-control-ops": ("src/judge.rs", "s.filter(|o| self.op(o).is_primary() && self.op(o).key() == key)", "s.filter(|o| self.op(o).key() == key)", "agreement"),
    "undo-covers-what-the-replica-holds": ("src/judge.rs", "_ => undone |= self.covers_in(c, s),", "Kind::Undo { key } => undone |= self.keyed(s, *key),\n                _ => {}", "agreement"),
    # Tree.
    "moves-by-id-only": ("src/judge.rs", "moves.sort_by_key(|&i| (self.derived[i].lamport, self.op(i).id));", "moves.sort_by_key(|&i| self.op(i).id);", "agreement"),
    "cycles-allowed": ("src/judge.rs", "if !is_within(&tree, *parent, node) {", "if *parent != node {", "agreement"),
    "nodes-known-from-anywhere": ("src/judge.rs", "check_move(self, *child, *parent, replay_past, op.link)?", "check_move(self, *child, *parent, self.all(), op.link)?", "agreement"),
    # Receipts and views.
    "receipts-need-no-closure": ("src/judge.rs", "if set.iter().all(closed) {", "if set.iter().all(closed) || !set.is_empty() {", "controls"),
    "empty-frontiers": ("src/judge.rs", "|| is_frontier && named.is_empty()", "|| is_frontier && named.len() > 99", "judge"),
    "receipts-adopt-the-past": ("src/judge.rs", "Ok(set)\n", "Ok(self.closure(set).filter(on_source))\n", "controls"),
    "adoption-needs-no-undo-level": ("src/rights.rs", "Kind::Receipt(_) => Caps::ADOPT.and(reaching(adopted)),", "Kind::Receipt(_) => Caps::ADOPT,", "rights"),
    "only-direct-restores": ("src/rights.rs", "targets.iter().any(|t| h.control(t).guarded)", "targets.iter().any(|t| h.op(t).branch != MAIN)", "rights"),
    "all-targets-must-be-guarded": ("src/rights.rs", "targets.iter().any(|t| h.control(t).guarded)", "targets.iter().all(|t| h.control(t).guarded)", "rights"),
    "ignore-foreign-controls": ("src/rights.rs", "foreign(t) || h.control(t).external", "h.control(t).external", "rights"),
    "only-direct-crossings": ("src/rights.rs", "foreign(t) || h.control(t).external", "foreign(t)", "rights"),
    # Status and detectors.
    "declined-without-a-receipt": ("src/review.rs", "if adopting.is_empty() {", "if adopting.is_empty() && self.live_declines(p, v).is_empty() {", "controls"),
    "controls-report-disputes": ("src/review.rs", "!matches!(self, Self::R1 | Self::R2)", "!matches!(self, Self::R1)", "controls"),
    "receipts-newly-adopt-everything": ("src/review.rs", "self.h.adopted(z) - self.h.view(self.h.past(z), MAIN)", "self.h.adopted(z)", "rights"),
    "an-old-choice-counts": ("src/review.rs", "self.h.heads(self.approving(v).filter(decides))", "self.approving(v).filter(decides)", "candidates"),
    # `Decline` (C1).
    "declined-text-shows": ("src/judge.rs", "!self.is_declined(Piece { op: c.op, k: c.k }, state)\n                && self", "self", "candidates"),
    "declined-moves-place": ("src/judge.rs", "moves.filter(|i| !declined(i))", "moves.filter(|i| !declined(i) || true)", "candidates"),
    "declined-deletes-hide": ("src/judge.rs", "k.is_some_and(|k| !self.is_declined(Piece { op: d, k }, state))", "k.is_some()", "candidates"),
    "declines-name-control-ops": ("src/judge.rs", "(any_kind || self.op(p.op).is_primary())", "(any_kind || !self.op(p.op).is_receipt())", "judge"),
    "declines-in-any-order": ("src/judge.rs", "|| !pieces.is_sorted_by(|a, b| a < b)", "", "judge"),
    "declines-past-the-end": ("src/judge.rs", "&& p.k < self.size(p.op)", "", "judge"),
    "declines-name-anything": ("src/judge.rs", "&& self.op(p.op).branch == op.branch\n", "", "judge"),
    "refusals-by-revert-unseen": ("src/review.rs", "Kind::Revert { targets } => targets.has(p.op) && self.is_others(d, p.op),", "Kind::Revert { targets } => targets.has(p.op) && !self.is_others(d, p.op),", "control_refusals"),
    "own-redos-are-refusals": ("src/review.rs", "&& d.author != i.author", "", "control_refusals"),
    "merges-cancel-refused-undos": ("src/candidates.rs", ".partition(|p| t.h.op(p.op).is_primary() || is_told);", ".partition(|p| p.k < 99 || is_told);", "control_refusals"),
    # The uncover rule (C1ru).
    "nobody-is-refused": ("src/judge.rs", "if !found.is_empty() && !self.held(op.author, op.branch).covers(Caps::ADOPT) {", "if found.len() > 99 {", "rights"),
    "uncovering-needs-no-adopt": ("src/judge.rs", "needs.and(Caps::ADOPT)", "needs", "rights"),
    "reverts-uncover-nothing": ("src/closing.rs", "    if !is_control_on_main(h, o) {\n        return Vec::new();\n    }\n    let mut found", "    if !is_control_on_main(h, o) || !matches!(h.op(o).kind, Kind::Undo { .. }) {\n        return Vec::new();\n    }\n    let mut found", "closing_rules"),
    "shown-before-counts-as-new": ("src/closing.rs", "&& h.past(o).iter().all(is_new)", "&& (h.past(o).iter().all(is_new) || true)", "closing_rules"),
    "only-approvals-count-as-shown": ("src/closing.rs", "let is_new = |z: Ix| !shows(h, h.past(z), c) && !shows(h, h.past_plus(z), c);", "let is_new = |z: Ix| !h.needs(z).covers(Caps::ADOPT) || !shows(h, h.past_plus(z), c);", "closing_rules"),
    "only-text-left-counts-as-shown": ("src/closing.rs", "let is_new = |z: Ix| !shows(h, h.past(z), c) && !shows(h, h.past_plus(z), c);", "let is_new = |z: Ix| !shows(h, h.past_plus(z), c);", "closing_rules"),
    "a-delete-shows-what-it-names": ("src/closing.rs", "let is_new = |z: Ix| !shows(h, h.past(z), c) && !shows(h, h.past_plus(z), c);", "let is_new = |z: Ix| !(h.op(z).branch == MAIN && h.targets(z).contains(&c)) && !shows(h, h.past_plus(z), c);", "release_causes"),
    "adopted-counts-as-shown": ("src/closing.rs", "let is_new = |z: Ix| !shows(h, h.past(z), c) && !shows(h, h.past_plus(z), c);", "let is_new = |z: Ix| !(h.op(z).is_receipt() && h.adopted(z).has(c.op));", "closing_rules"),
    "any-new-text-is-uncovered": ("src/closing.rs", "    if undone.is_empty() {\n        return Vec::new();\n    }\n    let is_deleted = |c: CharId| {\n        undone", "    let is_deleted = |c: CharId| {\n        c.k < 99 || undone", "closing_rules"),
    "who-uncovers-approves-nothing": ("src/review.rs", "|| self.h.uncovers(z).iter().any(uncovers)", "|| self.h.uncovers(z).iter().any(|c| uncovers(c) && c.k > 99)", "rights"),
    "who-uncovers-wants-only-that": ("src/trace.rs", "review.releases(i, p) && review.keeps(i, p)", "self.h.uncovers(i).iter().any(|c| (c.op, c.k) == (p.op, p.k))", "release_causes"),
    "restores-come-before-the-receipt": ("src/candidates.rs", "    on_source.retain(|(at, _), _| *at == source);\n", "", "release_causes"),
    "adopting-reopens-declines": ("src/candidates.rs", "is_refused(p, on_main) && !is_refused(p, on_source)", "is_refused(p, on_main) && !is_refused(p, on_source) && p.k > 99", "candidates"),
    # The report of unapproved text.
    "unrelated-approvals-clear": ("src/closing.rs", "h.held(h.op(z).author, MAIN).covers(Caps::ADOPT) && is_about(review, z, c)", "h.held(h.op(z).author, MAIN).covers(Caps::ADOPT) || is_about(review, z, c) && false", "release_causes"),
    "anyone-clears": ("src/closing.rs", "h.held(h.op(z).author, MAIN).covers(Caps::ADOPT) && is_about(review, z, c)", "is_about(review, z, c)", "release_causes"),
    # Linked copies (C3).
    "copies-beside-their-sources": ("src/judge.rs", "op.branch == MAIN && follows(p)", "op.branch == MAIN && (follows(p) || true)", "candidates"),
    "copies-of-other-text": ("src/judge.rs", "rest.starts_with(text.as_str())", "rest.len() >= text.len()", "judge"),
    "copies-of-other-deletes": ("src/judge.rs", ".all(|&c| wanted.contains(&c) || wanted.contains(&self.origin_of(c)))", ".any(|&c| wanted.contains(&c) || wanted.contains(&self.origin_of(c)))", "judge"),
    "undos-cover-later-copies": ("src/judge.rs", "&& !self.past(o).has(undo)", "&& self.has_copies()", "candidates"),
    "copies-in-any-order": ("src/copies.rs", "draft.witnesses = t.previous(w);", "", "candidates"),
    "copies-at-the-end": ("src/copies.rs", "found.next().map_or(0, |p| p + 1)", "found.next().map_or(0, |_| visible.len())", "candidates"),
    "a-single-copied-delete-uses-its-left-gap": ("src/copies.rs", "if len > 1 || !is_left_gap_clean(t, *op, &visible, pos) {", "if len > 1 {", "candidates"),
    # Rights.
    "own-undos-need-undo-any": ("src/rights.rs", "level: if key.author == op.author {", "level: if key.author == op.author && false {", "rights"),
    "copies-need-no-adopt": ("src/rights.rs", "return Caps::ADOPT.and(reaching(Set::one(link.source)));", "return reaching(Set::one(link.source));", "rights"),
    # The interference detector.
    "alarms-see-later-ops": ("src/interference.rs", "v.filter(|o| !review.h.past_plus(o).meets(batch))", "v - batch", "candidates"),
    "insertions-need-one-neighbour": ("src/interference.rs", "after_left.is_some() && after_left == right", "after_left.is_some()", "candidates"),
    "concurrent-undos-unnoticed": ("src/interference.rs", "Kind::Undo { .. } => h.covers_in(o, view).meets(behind),", "Kind::Undo { .. } => false,", "candidates"),
    "concurrent-deletes-unnoticed": ("src/interference.rs", "Kind::Delete { .. } => h.targets(o).iter().any(|c| hunk.inserted.contains(c)),", "Kind::Delete { .. } => false,", "default_tiers"),
    "moved-parents-unnoticed": ("src/interference.rs", "moved |= others.tree.get(&at) != Some(old);", "moved |= others.tree.get(&at).is_none();", "default_tiers"),
    "known-declines-unnoticed": ("src/interference.rs", "        approved\n    };", "        h.past(z)\n    };", "release_causes"),
    "woken-moves-unnoticed": ("src/interference.rs", "found.extend(changed.map(|(&n, _)| Alarm::Node(n)));", "drop(changed);", "default_tiers"),
    # The search.
    "the-skip-ignores-what-was-read": ("src/search.rs", "&& last.replica == 1\n                    && !known.meets(last.new)", "&& last.replica == 1", "reductions"),
    "one-id-order": ("src/trace.rs", "if taken + 1 < of {", "if taken + 1 < of.min(1) {", "reductions"),
    "a-replica-forgets": ("src/search.rs", "if !held[replica].within(known) {", "if !held[replica].within(known) && n > 9 {", "reductions"),
    # Properties.
    "p3-counts-every-reviewer-as-a-witness": ("src/properties.rs", "approving.filter(|z| self.t.h.past(z).has(m))", "approving.filter(|z| z != m)", "controls"),
    "p4-ignores-how-often": ("src/properties.rs", "if times != usize::from(!hidden) {", "if (times > 0) == hidden {", "controls"),
    "p4-ignores-copies": ("src/properties.rs", "self.t.h.op(i).is_primary() && self.t.role(i) == Role::Agent;", "self.t.h.op(i).is_primary() && self.t.h.op(i).author == AGENT;", "controls"),
    "p7-compares-the-signed-op-with-itself": ("src/properties.rs", "signed.filter(|&z| self.main != self.t.h.main(self.t.h.past_plus(z)))", "signed.filter(|&z| self.t.h.main(self.t.h.past_plus(z)) != self.t.h.main(self.t.h.past(z).with(z)))", "controls"),
    "p9-counts-copies-on-main": ("src/properties.rs", "order.retain(|c| self.t.h.op(c.op).branch == branch);", "order.retain(|c| self.v.has(c.op) && self.t.h.op(c.op).branch.0 <= branch.0);", "controls"),
    "p3-blames-what-the-mover-had-seen": ("src/properties.rs", "self.unseen_with(m) - had;", "self.unseen_with(m) - (had - had);", "default_tiers"),
    "p3-ignores-moves-that-wake-up": ("src/properties.rs", "if !places(signed_at) && !places(self.view) {", "if !places(signed_at) {", "default_tiers"),
    "p8-blames-the-base": ("src/properties.rs", "self.t.h.op(by).branch != MAIN || self.t.h.op(by).link.is_some();", "self.t.h.op(by).id > 0;", "default_tiers"),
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
        # Incremental builds would keep every mutant's object files.
        env = {**os.environ, "CARGO_INCREMENTAL": "0"}
        try:
            done = subprocess.run(command, cwd=copy, env=env, capture_output=True, text=True, timeout=600)
        except subprocess.TimeoutExpired:
            return ["no end within 600 s"]
    if "could not compile" in done.stderr:
        sys.exit(f"{new!r} does not compile:\n{done.stderr[-3000:]}")
    if done.returncode == 0:
        return []
    return sorted(re.findall(r"^test (\S+) \.\.\. FAILED", done.stdout, re.M)) or ["no test ran"]


def main(target):
    names = sys.argv[1:] or list(MUTANTS)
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
    with tempfile.TemporaryDirectory(prefix="mutants-") as build:
        main(build)
