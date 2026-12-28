# P2c-1: narrow Opus re-check of the contract Claude touched

> Historical record. For current scope and status see [work/2-s1.md](../work/2-s1.md).

Reviewer: a fresh Opus subagent (general-purpose, model opus, effort high). Scope: the two spots in Codex's code that Claude's fixes changed, `IndexedReplayPast::finish` and the store's tree `apply` wrapper, `bf747686c..6091228d3`. Verbatim report below; its snapshot paths are scratch.

---

# Re-review of `6091228d3`: the two product spots (P2c-1)

**Verdict: PASS / no blocker.** Two NICE_TO_HAVE findings: one comment that promises more than the code guarantees, and one untested defensive branch.

Snapshot: `/private/tmp/claude-501/s/505631173050/scratchpad/p2c1-recheck/snap` (commit `6091228d3`). Diff: `change.diff` (`bf747686c..6091228d3`).

## Spot 1: `IndexedReplayPast::finish` (`crates/deve-ledger/src/store/replay.rs:27-38`)

Old: `result.map_err(|_| self.error.unwrap_or(StoreCorrupt(kernel)))`.
New: return the stored error if there is one; otherwise `result.map_err(|_| StoreCorrupt(kernel))`.

| Stored error | Kernel answer | Old | New |
|---|---|---|---|
| None | `Ok` | `Ok` | `Ok` |
| None | `Err` | `StoreCorrupt(kernel)` | `StoreCorrupt(kernel)` |
| Some(e) | `Err` | `Err(e)` | `Err(e)` |
| Some(e) | `Ok` | **`Ok` (error dropped)** | **`Err(e)`** |

Only the last row changed, and it changed in the safe direction: an index-read failure can no longer be dropped silently.

- **Verified (read):** `contains` stores the error before the kernel sees `Err`. `answer.map_err(|error| { self.error = Some(error); LogCorrupt{..} })` runs before `contains` returns, and the `testkit` and non-`testkit` branches share that tail (`replay.rs:59-67`).
- **Verified (read): the changed row cannot be reached with today's kernels.**
  - Every call to the supplied source goes through `ReplayMetrics::question` (`deve-crdt/src/replay.rs:163-174`).
  - There are three call sites: tree cover (`moveop.rs:444`, `?`), tree revert (`moveop.rs:510`, `?`), and text `Past::contains` (`egwalker.rs:1442-1443`, which returns it directly). The text callers use `?` (`egwalker.rs:1036`, `1083`). Nothing swallows the result with `.ok()`, `unwrap_or` or a retry.
  - `?` turns `LogCorrupt` into `ApplyError::Membership`, and `ApplyError::corrupt` returns that error unchanged (`replay.rs:58-64`). The trait doc gives this as the contract: "An `Err` passes through the entry unchanged".
  - So the comment's claim "it propagates the failure today" holds.
- **Verified (read): no stale error carries over.** `IndexedReplayPast` is built per row (`engine.rs:520` and `engine.rs:541`) and `finish(self, ..)` consumes it, so an error from one row cannot reach the next.
- **Verified (read): a failed load leaves no partial state behind.** On `Err`, `load_text` skips `text.totals = next`, and both loads return `loaded?` after recording kernel counters, so the replica is discarded. If `contains` fails twice in one row, the second error overwrites the first; behaviour is otherwise as before.
- **Verified (run):** the stored-error-wins case (Some, Err) is covered by `cold_replay` corruption tests (`trusted_corrupt_missing_r_row`, `corruption.rs:179`, expects `StoreCorrupt("reach_R_op")` on two reads, not `"text replay"`; text only), which passed.

## Spot 2: `tree_apply` (`crates/deve-ledger/src/store/engine.rs:457-465`)

- **Verified (read): `judge`'s answers do not change.**
  - `tree_apply` is `kernel_replay()` under `cfg(feature = "testkit")`, then `tree.apply(event)`.
  - `kernel_replay` → `load_work` touches only the thread-local `LOAD`. It never touches the tree, the rows or the result.
  - The bump runs after `tree_event(id, op)?`, so `judge`'s order of early returns is unchanged.
  - `kernel_replay` cannot panic: `LOAD` is borrowed only inside tiny closures (`load_work`, `counting_load`, `replace`/`take` in `Observations::load`), and no borrow is held across `f()`. A `RefCell` double borrow is therefore impossible.
- **Verified: no effect without `testkit`.** The statement is `#[cfg(feature = "testkit")]`, so without it `tree_apply` is `tree.apply`. `cargo clippy --locked -p deve-ledger --features store --lib -- -D warnings` is clean, and so is the run with `store,testkit`.
- **Verified (read): it cannot count outside a load.**
  - `load_work` counts only while `LOAD` is `Some`. Only `Observations::load` sets it, as a thread-local, and its `Restore` guard puts back the previous value on return and on unwind.
  - Every `Observations::load` call wraps only `load_text` or `load_tree`: `engine.rs:186-189` inside `judge`, `lifecycle.rs:111-114`, `settlement.rs:138-141` (after `drop(engine)`), `reads.rs:341` and `reads.rs:377`, and `testkit.rs:382`.
  - Neither load reaches `judge`, `Text::apply` or `tree_apply`. Inside `judge`, the document load's scope closes before `text.apply` at `engine.rs:192`, and the tree branch never opens a scope.
  - So a `tree_apply` in `judge` that follows a document load in the same transaction counts nothing.
  - `profile::run` sets only `PROFILE`, never `LOAD`, and `test_profile_load` opens no load scope. The profiler's ordinary tree path therefore counted nothing before (direct `kernel_replay()` call) and counts nothing after; its behaviour is unchanged.
- **Verified (run):** `group_f_1k` and `group_f_10k` passed. With counting on, they make a first tree admission (the "tree" append, and the trigger in the wake case), which goes through `judge` → `tree_apply`, and they assert `kernel_replay == 0` (`scale.rs:508`). This empirical backing covers only the tree case. A tree judgment that follows a document load in the same transaction rests on the reading argument above.
- **Verified (grep): the load paths never call it.**
  - The store makes only four ordinary `apply` calls: `engine.rs:173` (`tree_apply`, in `judge`), `engine.rs:192` (`Text::apply`, in `judge`), `engine.rs:429` (inside `Text::apply`) and `engine.rs:464` (inside `tree_apply`), plus the profiler's ordinary paths at `engine.rs:585` and `engine.rs:595`.
  - The search covered `\bapply\b`, `MoveTree::apply`, `TreeReplica::apply`, `TextReplica::apply` and `EgWalkerText::apply`.
  - `tree_apply` has exactly two callers: `judge` and `profile_load(trusted = false)`. `load_tree` and `load_text` call only `apply_admitted`.

## Findings

1. **NICE_TO_HAVE: the doc comment on `tree_apply` claims more than it covers.**
   - Location: `engine.rs:457-460`, and the same claim in the new `trusted_replay` doc (`testkit.rs:105-108`): "a load that goes back to `apply` shows in that counter for both kernels".
   - Mechanism: the counter sits in the store's wrappers (`Text::apply`, `tree_apply`), not in the kernels. A load edited to call `MoveTree::apply` or `EgWalkerText::apply` directly would keep `kernel_replay` at 0. It would then show only through `kernel_judgments`, which `apply` raises only in the known cases (for the tree: a move of an existing node, or an `Undo`). A history of fresh moves only would not show it at all.
   - Impact: a reader may overestimate the power of negative control D. No product behaviour is affected.
   - Repair: say "a load that calls the store's `tree_apply` or `Text::apply`", or move the count into the kernel's `apply` under `deve-crdt`'s `testkit` (outside P2c-1's boundary; not recommended now).
2. **NICE_TO_HAVE: the one changed cell of `finish` (Some, `Ok`) has no test.**
   - It cannot be reached through today's kernels (above), so no integration test can hit it.
   - Repair: a crate-internal unit test that builds `IndexedReplayPast` on rows missing an R row, calls `contains` (which returns `Err`), then calls `finish(Ok(()), "tree replay")` and asserts the stored error, as `trusted_corrupt_missing_r_row` does. Optional: the branch is defensive and its correctness is evident from reading.

## Commands run (`CARGO_TARGET_DIR=…/p2c1-recheck/target`)

- `cargo clippy --locked -p deve-ledger --features store --lib -- -D warnings`: Finished, no warnings.
- `cargo clippy --locked -p deve-ledger --features store,testkit --lib -- -D warnings`: Finished, no warnings.
- `cargo test --locked -p deve-ledger --features store,testkit --lib group_f`: 2 passed (`group_f_1k`, `group_f_10k`), 1 ignored (`group_f_100k`), 0 failed.
- `cargo test --locked -p deve-ledger --features store,testkit --test store_reference cold_replay`: 20 passed, 1 ignored, 0 failed.
- `cargo test --locked -p deve-ledger --features store,testkit --test store_reference` (unfiltered differential, debug): exit 0, 129 passed, 1 ignored, 0 failed, 466.73 s (log: `scratch/store_reference_full.out`). This includes the store-against-reference differential suites (`store_cases`, the random fixtures), so it is run evidence that `judge`'s answers under `testkit` match the reference ledger after the change.
- A `--features store` (no `testkit`) run of `store_reference` was started and stopped. That test file is `#![cfg(all(feature = "store", feature = "testkit"))]`, so it would select zero tests. It is not evidence, and the non-`testkit` evidence is the clippy build only.

## Not covered

- The test changes in `change.diff` (`tests/cold_replay/*`, `tests/reachability/mod.rs`), which are reviewed elsewhere.
- The `testkit.rs` doc-comment change, apart from finding 1.
- Release builds, the `group_f_100k` case, and the workspace gates.
- Negative controls: no product edit was made to show that the counters have power.
