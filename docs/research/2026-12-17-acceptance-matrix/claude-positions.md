# Claude's positions for the acceptance matrix study (written 2026-12-17, before reading Codex's report)

> Historical record. For current scope and status see [acceptance/README.md](../../acceptance/README.md).

Questions: `.handoff/2026-12-17-acceptance-matrix-study.md`. (v) marks what I verified; the rest is inference.

## Q1. Inventory

- Seed rows from: each phase's 验收门 in `docs/roadmap.md` (Phase 2: A1–A4; Phase 3's list; 4; 5 incl. A5, A6; 5b; 6 incl. ADR 0022's 6a gates and `remote-mode-gates.md`; 7; 8), ADR Consequences gates, and each work item's acceptance criteria.
- Flows by surface. Phase 2 (engine API now, CLI at P7): init, device registration, grant/revoke, doc create/edit/view, rename/move/delete/restore, history, anchor, checkout, undo/redo, branch alias, host autostart, resend idempotency (A1), stale base without losing the draft (A1), error-code parity (A4). Phase 3: external edit, projection, crash recovery. Phase 4 (agents): MCP session, write on a proposal branch, review, partial adoption, per-author undo. Later phases by surface.
- (v) Existing tests: `crates/deve-crdt/tests` 14 files, `deve-ledger/tests` 37, `deve-model/tests` 1, `deve-proto-bench/tests` 13, `apps/deve/tests` 4. They cover library and store properties; no user-visible flow exists yet.

## Q2. Shape

- A row is a flow or a gate obligation, not a unit test. Columns: `id` (stable, e.g. `F-DOC-EDIT`, `G-A1-RESEND`), `kind` (flow | gate | bench), `title`, `surface`, `phase`, `owner` (work item), `tests`, `status` (planned | covered | retired), `source` (doc ref), `legacy` (legacy case IDs it replaces).
- Planned rows have no tests and name the owning phase; they never count as passing. At a phase's exit, every row of that phase must be covered or owner-retired.
- Unit, property and differential tests stay with their work items; the matrix names only the tests that show a flow or gate.

## Q3. Source of truth and check

- One TSV file, `docs/acceptance/matrix.tsv` (zero parse dependencies, diff-friendly), plus a short README with the column rules.
- Rows name tests as `path/to/file.rs::fn_name`.
- The check is a plain Rust test run by the existing `cargo test --locked --workspace`, so CI and `AGENTS.md`'s gates need no new step. It scans source text: the named file exists, contains `fn fn_name` under `#[test]`, and that fn is not `#[ignore]`; covered rows have at least one test; IDs are unique; phases and statuses are valid; every `legacy` ID exists in the legacy registry until that registry is retired.
- Limitation: macro-generated tests (proptest) are named at file level or by their wrapper fn. Exact resolution via `cargo test -- --list` would need cargo to recurse from a test; rejected for the gate, optional as a CI step later.
- No generator; the legacy one (v) was 186 files and 1.5 MB of source under `legacy/v0:tools/baseline`.
- Location: a tiny workspace member with no dependencies (e.g. `tools/acceptance`, `publish = false`) → a new crate, owner sign-off; or a test file in an existing crate (cohesion worse).

## Q4. Flow tests

- Now (before P6/P7): engine-level flow tests through `deve-core`'s public command API, one file per flow family.
- At P6/P7: scenario tests that run the real `deve` binary in a temp directory with `std::process::Command` (no new dependency), host autostart included; a shared support module keeps each flow test short; A4 parity runs the same command through CLI and IPC and compares codes; A1 crash and resend cases kill the process at named points.
- Agents run one flow with `cargo test -p <crate> --test <file> <fn>`; the matrix row gives the exact command.
- `snapbox`/`trycmd` transcripts are readable for agents but add dev-dependencies; decide at P7.

## Q5. Fit

- The matrix becomes the single index of acceptance: each work item adds or covers its rows in the same commit as the tests; its acceptance commands stay in its record. P8's evidence = the matrix check green + every Phase 2 row covered.
- Legacy matrices retire through the `legacy` column: a legacy row is deleted once a new row with tests names it.
- `AGENTS.md` gains one line: every user-visible flow and gate has a matrix row with a test; the matrix check is part of `cargo test`.

## Q6. Performance and memory

- The check is a file scan: milliseconds, no extra memory.
- Flow tests spawn processes; keep each fast and run them in the normal gate; long runs (spike 2, p99, 768 MB) are `bench` rows whose evidence is an artifact in `docs/research/` naming its commit; the check verifies the artifact exists; they do not run in `cargo test`.

## Q7. Plan

1. M0 (docs): matrix format and seed rows for Phase 2's gates and flows, existing coverage mapped. Owner signs the format.
2. M1: the check, with negative controls (delete a named test → fails; a covered row without a test → fails; `#[ignore]` on a named test → fails; duplicate ID → fails). Codex implements.
3. M2: backfill rows for the merged work (P2a–P5-4) with their existing tests. Codex implements, Claude verifies.
4. M3: from P5-5 on, each part adds its rows; P6/P7 add the flow harness and CLI flow rows.
- M0–M2 touch no file P5-5 edits.

## Q8. Owner decisions

1. The matrix is the single source of truth for flow and gate acceptance; format and location.
2. The check's home (a new dev-only crate or an existing crate).
3. The `AGENTS.md` line and the phase-exit rule (every row of the phase covered or owner-retired).
4. Legacy matrices retire through it.
5. `bench` rows with artifact evidence.
6. At P7: CLI scenario tooling (std only or `snapbox`).

## Q9

- The roadmap's 可用 lines name usage flows with no test obligation per flow; P8 collects evidence ad hoc; gates A1–A4 are spread over parts without row-level mapping.
