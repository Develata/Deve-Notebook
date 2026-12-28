# P2d-2: the fresh Opus review

> Historical record. For current scope and status see [work/2-s1.md](../work/2-s1.md).

A fresh Opus subagent (`general-purpose`, `model: opus`), 2026-12-12, given the `codex-reviewer` charter and a neutral bundle: the spec section, the commit, Claude's acceptance results and three mutation checks, no author's verdict. Scope: commit `183335a59` against base `ba89b01b4`. Its report follows, verbatim except that scratch paths are shortened. Its four SHOULD_FIX items were fixed by Codex in `cd26576ec`; see `docs/work/2-p2d.md`, "Implementation record", "P2d-2".

---

**Verdict: PASS / no blocker.** I found no error path that puts a damaged or rolled-back replica back into `hot`. I found no write exit that clears the stop flag, and no flaw in the `metrics_reader` close protocol. There are four SHOULD_FIX items, mostly about missing test or acceptance coverage.

The worktree is unchanged (HEAD `183335a59`, clean `git status`). Every change sits under `crates/deve-ledger/src/store/` and `crates/deve-ledger/tests/`, so the boundary holds.

## What I ran myself
- **The existing differential suites with hot replicas on.** These are the P2a, P2e, P2b and P2c-1 suites in the `store_reference` target. Release build, `--features store,testkit`, with `DEVE_TEST_REPLICA_BUDGET` set to 5000, 20000 and `u64::MAX`: **130 passed, 0 failed** at each budget. Each step also calls `test_check_hot`.
- **A1 negative controls, run on a `git archive` copy in the scratchpad** (the repository itself was not edited):
  - Tree judgment sent to `MoveTree::apply`: `hot_a1_tree_revert_chain` fails. The walk counter grows with N: **1001 at N=10³, 10001 at N=10⁴**. I stopped the N=10⁵ case because the mutated ingest walks on every op and was running quadratically.
  - Text judgment sent to `EgWalkerText::apply` (debug build):
    - `hot_a1_debug_oracle_append` fails with walk steps **1**. That is the `oracle` walk, so the store's counter does count the debug cross-check.
    - `hot_a1_text_cover_and_tree_v4` fails with walk steps **3**.

## Findings

**SHOULD_FIX 1: the three-budget differential is not in any acceptance command.**
- Evidence:
  - `tests/persistent/mod.rs:20` reads the budget from `DEVE_TEST_REPLICA_BUDGET`, which defaults to 0.
  - Only `persistent`, `settlement`, `reachability` and `cold_replay` read it.
  - No script or acceptance command sets it.
- Mechanism:
  - The spec puts "the differential suites at three budgets" in the `hot` target.
  - Inside `hot` there is only one small scripted three-budget case (`hot_differential_three_budgets_and_raise_after_hold`).
  - The large suites run at budget 0 in every listed command. At 0, the `test_check_hot()` calls added to them compare no text replica at all.
- Impact: The main evidence that Invariant H holds against the reference `Ledger` across random histories isn't produced by the P2d-2 acceptance. My runs above pass, so the code is fine; the gate is not.
- Smallest repair, either of:
  - add a `hot_*` test that runs those suites at 0, a tiny budget and unbounded;
  - or add the three env-var runs to the P2d-2 acceptance commands and the implementation record.

  The tiny budget should be about 20000 (holds two or three documents). The value 5000 mostly exercises the oversize drop, because one document already costs 4,712 to 5,352.

**SHOULD_FIX 2: the debug-walk negative control does not test what the spec states.**
- Evidence: `hot_a1_debug_oracle_append` (`tests/hot/a3.rs`) only shows two things:
  - in debug, `apply` on a reference replica bumps `oracle` for this fixture;
  - the checked path passes the gate.
- Mechanism: The spec's control is "a checked entry that still runs `reaches_all` must fail the gate". No in-tree test shows that the store's counter catches an `oracle` walk. If `judgment_kernel` dropped the `oracle` term from its sum, every in-tree test would still pass. My out-of-tree mutation shows the code is currently right.
- Also: the tree chain test collects `walking` but asserts only that it is empty. The spec's "counter grows with N" control exists only as the manual mutation, and that mutation is not in the integrator's list.
- Repair, plus a record entry for the two mutation controls with their numbers:
  - a testkit switch on the store side that routes the judgment through `apply`;
  - a debug test that uses it and asserts `judgment_kernel_walk_steps > 0` coming from `oracle`;
  - a release test that uses it and asserts the chain counter grows with N.

**SHOULD_FIX 3: one row of the stop table and one rebuild assertion are missing from the tests.**
- No `integrity_*` case has a settlement meeting `StoreCorrupt`; the only settlement case is P2e's injected fault. The code path is the same `write_exit(result.is_err())`, so the risk is low, but the spec asks for every row.
- `integrity_i5_rebuild_ordinary_commit_and_reload_errors` does reach the post-commit tree reload failure:
  - `DAG replay sequence` comes only from `scan_log`;
  - `reproject` passes the shifted frame, as the audit test shows.
- But it never asserts that the rebuild committed (for example, a new generation). That is the property that makes this the "after a committed rebuild" row.
- `identity_author` is not exercised. It uses the same `run_read` wrapper as the reads that are.

**SHOULD_FIX 4: an observation refusal stops the handle.**
- Evidence: `ObservationBranch` is returned from:
  - `check_observation`, before any write;
  - `deliver_bound` and `judge`.

  All three paths end in `run_delivery`/`settle_with`, so `write_exit(true)` stops the handle.
- Impact:
  - A caller who asks to observe a document that has a branch gets an unusable handle, though durable state is fine. This literally follows the stop table ("any other `Err` from a delivery stops"), but nothing requires it for a check made before any write.
  - Every observed call also scans all of `pending_frames` (`Observation::check`). For the observed path, that scan sits inside D41's timed interval.
- Repair:
  - refuse in `check_observation` before the transaction starts, without stopping;
  - and record the scan cost for P2d-3.

**NICE_TO_HAVE**
- I4's point-of-use check lives in `Probes::op_state` (`probes.rs:210`). It applies to every caller, but its only caller is stage 7 (`rules.rs:113`), so it matches the spec. Its two index lookups per miss are not counted by A3.
- The text judgment counter is taken inside `Text::apply_checked`, around the kernel call, not in `judge` as the spec words it. It is functionally the same; the record should say so.
- `hot_a1_tree_revert_chain` and `hot_h3_load_and_continue_at_scale` run their 10⁵ cases un-ignored, so every debug `cargo test --workspace` pays for them. H3 prints the phase split rather than asserting it (allowed: "times recorded, not gated").
- `backend.rs` now tracks the redb header on every read and write in testkit builds. This changes P2d-0's harness. It is needed for observers armed on other threads, and the crash suite passes.
- With testkit, `table_rows`, `test_edit_raw_row` and the other row-editing helpers now stop the handle when given an unknown table name. Test-only.
- `Gate` uses `lock().expect()`, including inside `Drop`. A poisoned lock would panic while dropping. Only test-only paths can poison it.
- The I1 tree case reaches the Lamport guard during the same judgment, not "a later structural failure of the resident replica". That is acceptable because the spec says I1 is not a gate. The record must classify it that way and keep the tree's evidence separate from the text's.

## Checked, no finding

**I1 / A1**
- `judge` calls only the checked entries, plus `apply_reporting_checked` for observed documents.
- `IndexedReplayPast::new(&self.rows, op)` asks only about candidates and `op.parents`, so it answers for an op not yet admitted.
- The labels are `"text judgment"` and `"tree judgment"`.
- On `LogCorrupt`:
  - the tree is replaced by `mem::take`;
  - the text replica stays in the engine, which is dropped on every `Err` path in both `run_delivery` and `Trial::run`.
- The per-source counter difference is taken around each judgment dispatch. No walking entry remains in the judgment path; `tree_apply` and `Text::apply` are compiled only for testkit profiling.

**I3**
- The strict mode is used only by `IndexedReplayPast`. Probes keep the lenient answer.
- The R row and the direct-parent shortcut are read in the same order as before.
- The test asserts the question was asked, the exact reason, `op_rows == 0`, and then `StoreStopped`, for all four states.

**I4**
- The count uses checked addition and is placed after the binding and limits checks, before the tree load and any raise.
- Tests cover the compensating pair passing the count, the healthy one-frame DAGs, and the 0→1 shift caught only by the audit. The shift passes `rebuild_derived`.

**I5**
- `Stop` is set-only (`set_if(true)` only). Every former `stopped =` assignment now goes through `write_exit`.
- `hot` is cleared on the next `&mut` entry and in `close`. `take` and `publish` are both gated on the flag.
- Every public read goes through `run_read`.
- An obtained `ReadView` checks the flag on each method.
- `repo`, `root_key`, `supported_versions` and `BatchTooLarge` keep their old behaviour.

**Hot LRU**
- Replicas are moved, never cloned. They are published only after `commit` returns `Ok`.
- Eviction is least-recently-used first. A replica larger than the whole budget is dropped.
- After a failed trial, replicas with a successful apply are dropped, and holds set `text = None`. The woken-then-held case is asserted through the `text_hold` barrier.
- A rebuild clears `hot` and reloads the tree.
- Reads never touch `hot`.
- Placeholder charge: `600·events + 8·chars + 32·links + 4096`.

**`Observation::check` soundness**: heads are keyed by the op's own branch, so a `MAIN` child never removes a branch op's head.

**`metrics_reader`**
- One lock covers the closed check, the stop check, the `Weak` upgrade and the in-flight count.
- `InFlight` drops its `Arc` before leaving the count.
- `close` and `Drop` mark the state closed, wait for the count to reach 0, then call `Arc::into_inner(db).close()`.
- The admission, snapshot, drop and stop-survives-write races are tested.

**`deliver_slice`**: takes the first frame unconditionally, cuts at `min(byte_cut, 4 MiB)`, 256 frames and the time cut, then commits once.

**`group_f` refactor**: the cold path keeps every original assertion. The warm path adds `hot_hits`, zero load frames and a zero walk counter.

**Changed existing tests, each consistent with what the spec signed off**
- `twice_corrupt` and the 2→1 question counts: owner item 4(a).
- `queries.rs`, the reorder and reopen: needed because the cut now stops after the first `StoreCorrupt`.
- `storage.rs`, the 45k damaged page moved last: same reason.
- `store_cases/lifecycle.rs`, the row now removed on the open handle: an offline removal would now be refused at open by I4.
- `reachability`'s new `group_b_random_live_continuation_then_reopen`: implements "on the same handle first".

## Not covered
- Mutation tests beyond the two A1 controls above, including any checked entry that still runs `reaches_all` (that would need a `deve-crdt` change).
- `--include-ignored` runs of my own on the `hot` and `integrity` targets; I relied on the integrator's results.
- The 10⁵ walking control (stopped because the mutated ingest ran quadratically).
- The crash suite beyond the integrator's report.
- A line-by-line audit of the panic table in the P2d-1 kernels.
- The P2d-3 charge calibration.

Mutation copy and run logs: in the session scratchpad (`rev2/`), not kept.
