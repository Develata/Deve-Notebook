# P2b code: Opus review (2026-12-07)

> Historical record. For current scope and status see [work/2-s1.md](../work/2-s1.md).

- **Under review:** Codex's P2b implementation (`gpt-6.2-sol`, xhigh), uncommitted on branch `p2b-index` against base `ecef0bfc4`, against `docs/work/2-p2b.md` (spec r3) and S1 with its errata.
- **Reviewer:** a fresh Opus subagent, with the `codex-reviewer` charter, read-only. This is the cross-model review for Codex-authored work.
- **Round 1: BLOCK,** 1 blocker, 2 should-fix and 5 nice-to-have. No product code defect was found; the blocker was a test that could not see what it claimed to.
- **Round 2,** on Codex's fixes: **PASS,** 0 blockers, 0 should-fix and 1 nice-to-have. The reviewer re-ran both of its mutants against the new tests, and both fail.

## Round 1 findings and what happened

| # | Class | Finding | Outcome |
|---|---|---|---|
| 1 | Blocker | Group E could not see a stale `reach_L_revoke` after a rebuild. The planted wrong row had a 7-byte key that no range scan reaches, and no op in the rebuild or random histories had a revocation in its past, so every `revoked` answer was `false`. The reviewer's mutant, which keeps the old table, passed every test. | Fixed by Codex. `check_rebuild` admits an op with `rv1` in its past and plants a 40-byte wrong row. `invariants()` checks `reach_L_revoke` row for row, and B's random histories must yield `revoked = true`. The mutant now fails `group_e_one_reach_table_missing` and `group_e_wrong_derived_rows_and_fault_before_commit`. |
| 2 | Should-fix | Dependency frames were counted only in `Context::admitted`. A judgment reading a parent's frame through `Rows::frame` passed `group_f_1k`. | Fixed by Codex. Frames are counted at `Rows::frame` under a per-`Engine::judge` `testkit` scope, excluding the judged op's own frame, replica loads and the shadow. The mutant now fails `group_f_1k`, by `OpId`. |
| 3 | Should-fix | No implementation record in the docs. | Claude writes it with the merge, as for P2e. |
| 4 | Nice | Group A's five mutants are hand-picked demonstrations, not the exhaustive checker run on each mutant. "Last revoking position" in A is computed by hand; C's source mutation is the real catch. | Recorded in the implementation record. |
| 5 | Nice | The rebuild ignores a malformed old `generation` row (`.ok()`), drawing a fresh one; P2a returned `StoreCorrupt`. | Kept: it matches the spec's "when the old one's row is still readable". Recorded. |
| 6 | Nice | The open checks the pin before `ReadRows::read`, so missing tables with a wrong pin report `PinMismatch`; missing `meta` keys report `meta.descriptor`, `meta.repo` or `meta.limits`. | Kept. Recorded. |
| 7 | Nice | Group D never asserted that `t0`'s `leaf` is `None` before the trial. | Fixed by Codex: asserted in L and R. |
| 8 | Nice | `testkit` counter calls were added inside `engine::log`, the body of `load_text` and `load_tree`, which P2c-1 owns. | Kept, `testkit` only. P2c-1's handoff is told to expect it. |

## Round 2 finding

| # | Class | Finding | Outcome |
|---|---|---|---|
| 1 | Nice | `JudgmentScope::drop` takes the A3 counters' mutex with `expect`. A poisoned lock during unwinding would abort instead of failing the test. Theoretical. | Left as is; noted for a later touch of `testkit.rs`. |

## What the reviewer checked as correct

- **The trie port:** union, insert and link match P1, including the rule for equal entries.
- **The chain policy:** current tails among `parents` only; the largest size, then the smallest primary `seq`.
- **The fold order:** L is `parents` then `auth_deps`; R is `parents`.
- **Writes:** the own-leaf draft, postorder persisting and backfill; only reachable nodes are written; revocation rows keep the smaller position.
- **One write path:** every path goes through `project_admission → reach::admit`. No index state lives on the handle, and the `Engine` is dropped before `restore_savepoint`.
- **The probe order:** as specified. R's shortcut covers `parents` only, and the antichain choice uses a strict `<`.
- **Reads and recovery:** the heads read; the recovery entry's lock, schema, binding and pin checks, with primary tables only, in one transaction; the ordinary open stays strict.
- **Corrupt input:** no panic on stored data in product code. Decoders check bit order and child IDs, and recursion is bounded.
- **Boundaries:** no change to `rules.rs`, `views.rs`, `authz.rs`, `deve-model`, `deve-crdt`, `deve-proto-bench` or `Cargo.toml`. P1's `trie.rs` and `index.rs` are included by path, unchanged.
- **After the fixes:**
  - settle reads the woken op's own frame outside the judgment scope;
  - replica loads do not go through `Rows::frame`;
  - the rebuild opens no judgment scope;
  - the scope nests last-in-first-out and is dropped on unwinding;
  - the only change outside `testkit` binds `Rows::frame`'s result before returning it.

## Claude's acceptance runs

The worktree ran all of P2b's acceptance commands, every one with exit 0, both before and after the fixes:

- `cargo test --locked --workspace`: 519 passed, 4 ignored;
- `-p deve-ledger --include-ignored`: 110 passed;
- `--features store,testkit --include-ignored`: 234 passed, 0 ignored.
