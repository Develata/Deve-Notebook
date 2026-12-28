# Design study: Deve-Notebook's automated acceptance matrix

> 历史记录。现行范围与状态见 [acceptance/README.md](../../acceptance/README.md)。

You are doing an independent design study, read-only. Do not edit any file, do not commit, do not push. Answer in a written report.

## Goal

The owner wants Deve-Notebook to have the automated acceptance matrix it should have had from the start of the rebuild, so that every usage flow is guaranteed by automated tests, and wants it implemented step by step (Codex may implement it). The owner's words, verbatim:

- "在 deve-notebook 的代码实现中，需要注重补齐自动化验收矩阵，保障每个使用流程（这对 agent 很重要）。注重高内聚低耦合、架构设计的优雅简明、性能与内存优化，有未决项就停下来和我讨论清楚。"
- "现在研究，先把这边原本就应当有的自动化验收矩阵给拟定清楚，并且逐步实现（可以派 codex 实现）"

Agents (Claude Code, Codex, and agents using Deve through its CLI and later MCP) are primary users of Deve and primary implementers of it. A flow without an automated acceptance test is one an agent can break, or be broken by, without anyone noticing.

Design the matrix: what it contains, its form, how it is checked mechanically, how it relates to the project's existing acceptance practice, and an implementation plan in parts. For each question give your recommendation with reasons, the alternatives you rejected and why, and the risks. Cite documents and code by path and section or line. Separate what you verified from what you infer. Say explicitly where a choice needs the owner's sign-off (a new concept, a new crate or dependency, a change to `AGENTS.md`, the gates, CI, or the docs track).

Read only this repository (including the `legacy/v0` branch via `git show legacy/v0:<path>`) and the web. Do not read anything under `~/Library/Application Support/Claude/` or `~/.codex/visualizations/`, or any file under `.handoff/` other than this one (they hold other parties' positions; the study must be independent).

## Context

Repository `~/gitclone/Deve-Notebook`, branch `main` at `a8ac24568`. A Rust rebuild (edition 2024) of a self-hosted collaborative Markdown notebook where humans and AI agents edit the same documents, with a signed op ledger, full history and peer-to-peer sync. Phases 0, 1a and 1b are done; Phase 2 (ledger, engine, host process, CLI) is under way: work item P5 (engine, `deve-core`) is at P5-5, which is being implemented now in a separate worktree that touches `crates/deve-core` (new) and three narrow places in `crates/deve-ledger`; P6 (host and IPC), P7 (CLI) and P8 (phase exit) follow. There is no host, CLI, MCP, server or client yet. Workspace members today: `crates/deve-model`, `deve-crdt`, `deve-ledger`, `deve-proto-bench`, `apps/deve`.

Read first:

- `AGENTS.md` (the gates, the property/differential and cross-model rule, owner approval list, conventions); `.github/workflows/check.yml`; the workspace `Cargo.toml`.
- `docs/roadmap.md`: every phase's 验收门 and 可用 lines, the input probes, and the 文档轨道 (docs track) section, especially the rows that retire `registry/`, `coverage-matrix.md`, `acceptance-matrix.md`, `features/operation-coverage.md` and `acceptance-cases/` row by row.
- `docs/architecture.md` (the invariants and the concept table).
- `docs/work/2.md` ("Goal and exit", "Work items" P5–P8, especially P8's evidence collection and legacy-case mapping, "Gate map"); `docs/work/2-p5.md` (how a work item states acceptance commands, negative controls and records); the "Acceptance" or equivalent sections of the other `docs/work/*.md` items, including `remote-mode-gates.md`.
- ADRs `docs/adr/0016`–`0025`, especially the Consequences sections that name gates by phase (for example `0022-projection-dialect-and-byte-fidelity.md`).
- The legacy acceptance system, as prior work and as the inventory still to be carried over: `docs/acceptance-matrix.md`, `docs/registry/acceptance-matrix.tsv`, `docs/registry/acceptance-impact.json`, `docs/registry/acceptance-producers.json`, `docs/coverage-matrix.md`, `docs/acceptance-cases/`, `docs/features/operation-coverage.md`, and the legacy generator `git show legacy/v0:tools/baseline/` (list and read what is relevant). Judge what worked and what was overhead.
- The existing tests: `crates/*/tests/`, `apps/deve/tests/`, and in-crate test modules; how earlier work items named and ran their acceptance commands, and their records under `docs/research/` and `docs/work/`.
- The web, for prior art on traceability between requirements or flows and tests in Rust projects (for example test-ID annotations, `cargo nextest` filters and JUnit output, `trycmd`/`snapbox` for CLI scenario tests, `insta`), and on acceptance suites agents can run. Keep dependencies light: the server target is 768 MB, and every new dependency needs a written reason and its memory and build cost.

## Questions

- **Q1. Inventory.** List the acceptance obligations the accepted documents already create: each phase's gates (A1–A6 and the named spikes), ADR Consequences gates, work-item acceptance criteria, remote-mode gates, and the legacy inventory still to be carried over. List the usage flows Deve will have, by phase and by surface (library API, CLI, host IPC, MCP, WebSocket, desktop, browser, Android, iOS), with the flows agents depend on marked. Map what is already covered by existing tests and what is not. Keep this table compact; it is the seed of the matrix.
- **Q2. Shape.** What is a row (a flow, a requirement, a gate, a case), what are its columns (for example ID, flow, surface, phase, owning work item, test identifiers, status, evidence, negative control), and at what granularity. How planned rows for later phases are represented without pretending they pass. How it stays small and readable for both humans and agents.
- **Q3. One source of truth and its check.** The file format and location; how a row names its tests so a machine can resolve them (test path and function name, a test-ID attribute or naming convention, a `cargo test` filter); a mechanical check, run by the existing gates (`cargo test --locked --workspace`) or CI, that fails when a row's test is missing, renamed, ignored or not run, when a test claims a row that does not exist, or when a flow lacks a row. Say whether the check is a plain Rust test, a small `xtask`, or a binary, and why. Avoid a generator unless you show it pays for itself (the legacy one is evidence).
- **Q4. Usage-flow tests for agents.** How flow-level acceptance tests should be written once the host and CLI exist (P6, P7): end-to-end scenarios through the public surfaces, deterministic, with error-code parity (A4), crash and resend cases (A1); a shared harness so each flow test stays short; how agents run the whole suite or one flow and read the result. What can be done now, before P6 and P7, at the library and engine level.
- **Q5. Fit with existing practice.** How the matrix relates to per-work-item acceptance commands, negative controls, P8's evidence collection and legacy-case mapping, the docs track's row-by-row retirement of the legacy matrices, `AGENTS.md`'s gates, and CI, without creating a second source of truth. What `AGENTS.md` and the roadmap would need to say.
- **Q6. Performance and memory.** The cost of the check and of flow tests in CI time and memory; how to keep the gate fast; any bench or memory gates (for example the 768 MB budget, p99 latency gates) that belong in the matrix and how they are recorded when they run outside `cargo test`.
- **Q7. Implementation plan.** Parts, each small, reviewed and merged on its own, with its acceptance commands and negative controls (for example: delete a test a row names → the check fails; add a row without a test → fails; mark a test `#[ignore]` → fails). Which parts can run now without touching the files P5-5 is editing (`crates/deve-core`, `crates/deve-ledger`). Which parts are good to hand to Codex as an implementer. Where the matrix's rows for P5-5 to P8 get filled in as those parts land.
- **Q8. Owner decisions.** Every decision this needs from the owner, in order, with draft wording.
- **Q9. Anything else.** Gaps or contradictions in the accepted documents about acceptance, and anything the questions miss.

## Report back

A markdown report with one section per question: recommendation, reasons with citations, rejected alternatives, risks, a line "Verified / inferred", and a line "Needs the owner: yes/no — why". End with the Q8 list.
