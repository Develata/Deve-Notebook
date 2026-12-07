# P2c-0 evidence

For `docs/work/2-p2c.md`, "Implementation record", P2c-0.

- `acceptance.out`: every acceptance command on `e9a0a6a69`, run by Claude in the worktree, with exit codes; the release run's `--list` and per-name results; the release profile; the watchdog's negative control run alone (`P2C_WATCHDOG_CONTROL=1`) under an outer 60 s limit, and its `#[should_panic]` sibling alone.
- `negative-controls.md`: 19 temporary product edits, each with the tests that failed and the message each failed with, in debug and, for group C, release builds; each source's SHA-256 before and after. Run by `negative-controls.py` (the edits are its `CONTROLS` table) on the tree of `e9a0a6a69` before its last test-only edit, which split the watchdog test in two; no catching test changed.
- `reasons-classified.tsv`: the 115 distinct `LogCorrupt` reasons in `deve-crdt`'s product code, with their source lines at `e9a0a6a69`, each classed as asserted by an integration test (and whether the fuzz below reached it), asserted by a unit test on hand-built inconsistent state, or asserted by no test, with the class of reason.
- `reach-tally.tsv`, `reach-fuzz.rs`: which reasons the entry reaches. A scratch fuzz, adapted from the Opus reviewer's (`../2026-12-07-p2c0-opus-review.md`) to count each reason, run once at `f3e3c838c` in a release build: 2,000 seeds, six membership sources (exact; 5 % and 30 % of answers flipped; always yes; spurious yes; coin flip), corrupt events and random causal orders. Not part of the test suites. The first row (`__dump`) is the fuzz's own bookkeeping.
