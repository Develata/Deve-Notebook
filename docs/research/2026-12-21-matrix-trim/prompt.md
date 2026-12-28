# Study: which rows of the acceptance matrix earn their cost

> 历史记录。现行范围与状态见 [acceptance/README.md](../../acceptance/README.md)。

Read-only study. Change no file. Your report is one of two independent inputs to
a proposal that the owner signs. The other was written before yours and is not
shown to you.

## Goal

Propose how to trim `docs/acceptance/flows.toml` and its tool, `tools/acceptance/`,
so that the matrix proves what its users rely on at the lowest standing cost. Or
show, with evidence, that some part should stay as it is.

The owner's words:

- 2026-12-17: "在 deve-notebook 的代码实现中，需要注重补齐自动化验收矩阵，保障每个使用流程（这对 agent 很重要）。注重高内聚低耦合、架构设计的优雅简明、性能与内存优化"
- 2026-12-21: "一般怎么时候会跑完整验收？" and then "Yes, slim it down" (about how often it runs)
- 2026-12-21, on a proposal to freeze new library and engine rows, study how to trim the existing ones, and keep end-to-end, crash-recovery and invariant rows: "Take all four"

So these are fixed, not open:

- The matrix stays, as the source of flow-to-verification bindings.
- Rows for end-to-end flows, crash recovery and invariants (A1 to A6) stay.
- A row counts as passed only by a run that executed its tests.
- Work that is not done stays visible as not done.
- No new `library` or `engine` rows (D86).

## Context

Repository: `~/gitclone/Deve-Notebook`, branch `main`, at the commit
`git rev-parse HEAD` prints. Read first:

- `AGENTS.md`, "Gates" (D77, D85);
- `docs/acceptance/README.md` and `docs/acceptance/flows.toml`;
- `docs/research/2026-12-17-acceptance-matrix/joint-record.md` and
  `stickymd-lessons.md`: what was signed on 2026-12-17, and why;
- `docs/research/2026-11-18-decision-log.md`: D19, D61 to D64, D77, D79, D86;
- `docs/work/2-p6-rows.md`; the row and gate sections of `docs/work/2-p5.md`,
  `docs/work/2-p6.md` and `docs/work/2.md`;
- `tools/acceptance/src/` and `tools/acceptance/tests/`;
- `.github/workflows/check.yml`.

Use the history as evidence: `git log -p -- docs/acceptance tools/acceptance`, the
review records under `docs/research/`, and the negative controls in the work items.

## Questions

1. **What does each kind of row catch that nothing else does?** Classify all rows,
   by a rule a script can apply, and count each class. For each class name the
   defect it would catch that `cargo test --locked --workspace`, clippy, the
   compiler or a review would not. Give real cases from the history where a row
   or a lint rule caught something, and real cases where every row passed and a
   defect was found some other way. Say when you found none.
2. **What does each class cost?** Edits per week, lines, lint failures caused by
   a rename or a reworded heading, run time, context an agent has to read.
3. **Which rows go, which merge, which stay?** Give the rule, then apply it: a
   list by row `id` for every row that goes or merges, with the guard that
   remains for its promise. Look hard at rows whose test is the only statement of
   a signed promise, and at promises whose `ipc` or `cli` row is still `planned`:
   nothing may lose its only guard, or stop showing as not done.
4. **Which row fields and lint rules stay?** `spec`, `quote`, `control`,
   `covers`, `obligations`, `audience`, `mode`, `lane`, `phase`, `due`. For each:
   what it has caught, and what breaks without it. Consider a compile-time or
   test-time check in Rust where it proves more than reading Markdown does.
5. **What of the tool stays?** Discovery by nextest, the JUnit comparison, the
   scan of inputs, the reuse of recorded passes, the command rows. D77 relies on
   reuse to keep a finished part cheap: with the rows you keep, is reuse still
   worth its code? Estimate the run time without it from recorded evidence. Run
   no timing yourself.
6. **CI.** `gates` runs the workspace tests and `matrix` runs the bound tests
   again. Propose one arrangement that runs each test once and still proves that
   every bound test ran.
7. **The path from here.** Steps in order, each of which leaves the gates green,
   with its size. The work starts after P6 closes. Say what must not wait.

For each recommendation give the strongest argument against it, and what would
change your mind. Keep facts (with `file:line` or a commit), inferences and open
points apart. If two designs are close, give both and pick one.

## Constraints

- Read-only. No build, no test run, no `cargo` command that compiles: other
  sessions are running timed checks on this machine. `rg`, `git`, `python3 -I`
  over the TOML, and reading are fine.
- Do not touch or read `experiments/ui-spike`, the competitor survey, or any
  repository outside this one.
- Do not commit, push or write anywhere.
- This repository is public. Quote nothing from a private repository.

## Report

In English, at most about 2,500 words, plus the list by row `id` as an appendix.
Lead with the recommendation. Then the answers to the seven questions, in order.
