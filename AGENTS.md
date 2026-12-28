# Deve-Notebook — agent guide

Deve-Notebook is being rebuilt from scratch: a self-hosted collaborative Markdown notebook where humans and AI agents edit the same documents concurrently, with full history and peer-to-peer sync. Phases 0, 1a and 1b are done. Op v1 is frozen as rules version 1 (ADR 0025, D42). Phase 2, the ledger, engine and host process, is written and merged. Its measurements run when there is need for them (D157), and the rest of its exit is still owed (`docs/work/2-p8.md`). The code of the next phases is on branches of its own, and none of it enters `main` before Phase 2 is accepted (D149).

## Read first

- `docs/architecture.md` — target architecture, invariants, concept table. Keep it short.
- `docs/roadmap.md` — phases, acceptance gates, docs track, and the table of legacy code worth porting.
- `docs/adr/0016`–`0020` — the decisions; `docs/research/` — the evidence behind them.
- The legacy implementation lives on branch `legacy/v0`. Read it with `git show legacy/v0:<path>` and port logic deliberately, with tests; never bulk-copy.
- Legacy docs still under `docs/plan/`, `docs/features/`, `docs/acceptance-cases/` and `docs/registry/` describe the legacy system. Treat them as an inventory of behaviour to carry over, not as the current contract.

## Work items

Each work item states its goal, roadmap phase, acceptance commands, boundaries, and the docs it updates. Update docs in the same commit as the behaviour (see the docs track in the roadmap).

Update the acceptance row in `docs/acceptance/flows.toml` in the same change as an observable flow. Run the named tests through the required surfaces. Record negative controls and unavailable environments in the work item. An item closes only when its due rows have execution evidence (`docs/acceptance/README.md`).

## Gates

```bash
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo clippy --locked --workspace --all-targets --target x86_64-unknown-linux-gnu -- -D warnings
cargo test --locked --workspace
cargo run --locked -q --manifest-path tools/acceptance/Cargo.toml -- check
```

The second clippy lints the code that only Linux compiles (D85). It runs on a Mac without a container; install its target once with `rustup target add x86_64-unknown-linux-gnu`. On Linux the first one covers it.

The matrix check reuses a recorded pass only when every input of a row is unchanged. How much runs, and when (D77):

| When | What runs |
|---|---|
| While developing | fmt, the host's clippy and the tests of the changed crates |
| A part of a work item is done | Every gate above, the part's own commands, and the heavy (`#[ignore]`) suites of the crates whose inputs changed |
| A work item (a P) is done | The same, with `check --no-reuse`, and the heavy suites of every crate the item changed |
| A phase is done | Everything from nothing: all heavy suites, and `check --no-reuse` in a fresh `CARGO_TARGET_DIR` |

Heavy suites run in release only, once per input. Older specs that list them in debug as well are amended by this table.

**Build caches go when their work is over (D99).** That is the end of the run for a fresh `CARGO_TARGET_DIR` and for mutation runs, and the merge for a part, its reviews and controls and the integration checkout included. Delete only Cargo's own folders (`debug`, `release`, `doc`, `<target triple>`, and the same inside `product`), by exact path and when nothing uses them. New evidence lives in `<git common dir>/deve/evidence/`, for all worktrees together. That directory, the earlier `acceptance/` and `nextest/`, reports and logs stay.

Changes to `deve-crdt`, `deve-ledger`, sync or history also need property or differential tests and a cross-model review before they land.

**What a review can stop (D149).** A finding holds the work up if data can be lost or damaged, if it opens a hole in the security, or if a frozen format or interface would change. Every other finding goes on a list that the writer of the part works through, without a review of its own.

## Owner approval required

- Adding or changing an invariant or a first-class concept (record an ADR).
- Changing the op format (frozen after Phase 1b) or the crate dependency direction.
- Deleting docs that still carry behaviour not yet covered by new tests.
- Push, tag, release.

## Conventions

- Rust edition 2024; toolchain pinned in `rust-toolchain.toml`. `thiserror` in libraries, `anyhow` only in binaries.
- Identity by IDs; an ID miss never falls back to a path lookup.
- This repository is public. Nothing from a private repository goes into a file, a commit message or a review record: link to it, and state only what Deve decides (D73).
- 512 MB RAM is the smallest server that Deve must work on (D104), and no reason to drop a feature (D158). 128 MB should do for one person, if nothing of weight is given up for it (D159). Capacity may grow with the machine. Formats and the rules that devices share may not. Justify the memory cost of every new dependency.
- No new crate, concept or dependency without a reason written in the work item.
- Conventional commit messages; stage exact paths.
