# Round 2: attack a second design for trimming the acceptance matrix

> Historical record. For current scope and status see [acceptance/README.md](../../acceptance/README.md).

Read-only discussion. Change no file. In round 1 an independent study of the
matrix recommended merging 50 rows and defaulting some fields. Its report is
`.handoff/2026-12-21-matrix-trim-round1-report.md`; the question it answered is
`.handoff/2026-12-21-matrix-trim-study.md`. Read both, then the files they name.

After round 1 a second design came up. Try to break it. If it fails, say where.
If it holds, say what it still needs. Do not defend round 1 for its own sake.

## The second design

The file gets two kinds of entries.

1. `[[flows]]`, as today, for: `ipc`, `cli` and later outward surfaces; commands
   and external evidence; every planned row; and those `engine` and `library`
   rows that guard A1 to A6, or a crash and recovery promise.
2. `[[suites]]`, new, for the tests that the other required `engine` and
   `library` rows bind. One entry per test binary, feature set, profile and
   lane, with one line per test:

   ```toml
   [[suites]]
   binary = "deve-core::commands"
   features = ["deve-core/testkit"]
   due = "P5"
   lane = "pr"
   tests = [
     { test = "edit::chunks::chunked_insert", covers = ["doc.edit", "C8"] },
     { test = "undo::state::redo_restores", covers = ["redo.ops", "C6"] },
   ]
   ```

   The tool proves for a suite what it proves for a row: every listed test
   exists in the compiled binary, ran, and passed; reuse works per suite; the
   reverse check of obligations reads `covers` of each test. A suite has no
   `outcome`, `quote`, `control`, `audience`, `mode` or `phase`. What each test
   proves is said by the test and by the work item that signed it.

3. Suites are closed lists. D86 already stops new `engine` and `library` rows,
   so new tests of that kind run under `cargo test --workspace` alone.

An estimate over the current file, with a crude rule for "crash and recovery":
231 of the 281 required `engine` and `library` rows move; they take 4,245 lines
today and become 34 suites with 306 tests in about 510 lines. All 491 configured
keys stay bound. Round 1's proposal saves about 2,200 lines in total.

The reasoning: the study found that a row of this kind protects against a test
that disappears, is ignored or is configured out, and that it found no defect
that only such a row had caught. One line per test buys that protection. The
other fourteen lines repeat what the work item says.

**CI.** Leave the two jobs as they are. They run in parallel, nobody waits for
them, and the workspace job runs sibling tests in one process, which nextest
does not (`docs/work/2-p6.md`, "The endpoint test's flake").

## Questions

1. What does the second design lose that the owner would miss? Name rows whose
   `outcome`, `quote` or `control` carries something that neither the test nor
   the work item says. Sample at least 40 of the 231 rows across all crates,
   chosen by a rule you state, and compare each with its test and its spec.
2. Which `engine` and `library` rows must stay flows? Give the rule and the list
   by `id`. Consider the 10 rows tagged A1 to A6, crash, recovery and rollback
   rows, rows that stand in for a planned `ipc` or `cli` row, and rows whose test
   needs a platform.
3. Is per-test `covers` as strong as today's reverse check? Where does it get
   weaker or stronger?
4. Does a suite per binary make reuse coarser in practice? The fingerprint
   depends on packages and scanned sources; check in `tools/acceptance/src/`
   whether two rows of one binary can have different fingerprints today.
5. What does the tool need for `[[suites]]`: modules, lines, tests, and what can
   be deleted afterwards? Would it be simpler to allow a row without the prose
   fields when it binds only tests of these two surfaces, with no second kind of
   entry?
6. Should suites be closed lists, or should the tool also report a test in a
   listed binary that no suite names? Say what each choice costs.
7. Is leaving CI as it is right? What would make a single run worth it?
8. Your verdict: round 1's proposal, the second design, a mix, or neither. Give
   the strongest argument against your choice.

## Constraints

- Read-only. No build, no test run, no `cargo` command that compiles. `rg`,
  `git`, `python3 -I` over the TOML, and reading are fine.
- Do not touch or read `experiments/ui-spike`, the competitor survey, or any
  repository outside this one.
- Do not commit, push or write anywhere.
- This repository is public. Quote nothing from a private repository.

## Report

In English, at most about 1,800 words, plus the list of rows that must stay
flows. Lead with the verdict. Keep facts (with `file:line`), inferences and open
points apart.
