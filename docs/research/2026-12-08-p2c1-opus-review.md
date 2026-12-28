# P2c-1 core: fresh Opus adversarial review

> Historical record. For current scope and status see [work/2-s1.md](../work/2-s1.md).

Reviewer: a fresh Opus subagent (general-purpose, model opus, effort high), from a neutral brief. Under review: the Codex-authored product change `665637c5a..bf747686c` (P2c-1, the store's loads through `apply_admitted`). Cross-model: the author is Codex (gpt-6.2-sol), the reviewer Claude Opus. Run on a snapshot, 2026-12-08. Verbatim report below; how each finding was answered is in `docs/work/2-p2c.md`, "Implementation record", P2c-1.

---

# P2c-1 review (`665637c5a..bf747686c`): trusted cold replay in `deve-ledger`

**Verdict: PASS / no blocker.** There are 2 SHOULD_FIX, 1 NEEDS_VERIFICATION and 4 NICE_TO_HAVE findings, plus 2 observations about the landing.

The product change does what the spec's "The store's loads (P2c-1)" asks:
- `log` decodes rows with a parse-only decode that never calls `check_static`.
- Both loads call `apply_admitted` with a membership source that reads the R index in the load's own transaction.
- `Limits` is gone from the load. The totals still use checked addition, and `docs.next_seq` is still checked.
- Every other path keeps `decode_kept`.

The weak points are in the proof's instruments and the coverage of group E, not in load behaviour.

## Findings

### SHOULD_FIX 1: "kernel replay" and "trusted replay" have no power of their own; only `kernel_judgments` catches a return to `apply`

- **Location.**
  - `store/engine.rs:427-428`: `kernel_replay()` is now counted only inside `Text::apply`. The old count in `log`, which ran after every replay, is gone.
  - `engine.rs:511-513` and `532-534`: `trusted_replay()` is bumped by the caller before the kernel call, whichever kernel function follows.
- **Evidence.** These were temporary mutations, each reverted and checked by SHA-256. I ran `cold_replay` and `group_f_1k` after each.
  - **`load_tree` calls `tree.apply(&event)` instead of `apply_admitted`.** `kernel_replay` stays 0 and `trusted_replay` still equals the rows. The first assert to fail is `kernel_judgments` (`tests/cold_replay/mod.rs:66`; for example 1003 against 0 in `cold_load_1k`).
  - **`load_text` calls `text.replica.apply(&event)`, bypassing the `Text` wrapper.** The same happens: `kernel_replay` is 0, and `kernel_judgments` fails (`mod.rs:66`, `reach/scale.rs:509`).
  - **`load_text` uses the literal old path, `text.apply(&event, Limits::default())`.** Here `kernel_replay` does fire (`mod.rs:64`, `scale.rs:508`).
  - **The asymmetry:** a text replay through the `Text` wrapper is counted, a tree replay never is, and neither is a text replay that bypasses the wrapper.
- **Mechanism.**
  - No `MoveTree::apply` is ever counted as kernel replay; only the profile's untrusted path calls `kernel_replay()` by hand.
  - `trusted_replay` is bumped by the caller, so it equals `replica_load_frames` by construction.
  - The walk-steps gate was never shown to fire on its own, because the judgments assert fires first in every mutation.
- **Impact.**
  - For the tree, the counter named by spec control D ("load through apply again (kernel replay > 0)") cannot show that control.
  - "Trusted replay equal to the rows" has power only together with `kernel_judgments == 0`.
  - The gate set as a whole still catches the regression, and in every case it does so through `kernel_judgments`. That rests on deve-crdt's `apply` always counting at least one judgment.
- **Smallest repair**, within P2c-1's boundary:
  - Route the judge's tree `apply` through a store helper that calls `testkit::kernel_replay()`, as `Text::apply` does. Outside a load it is a no-op.
  - Document that `trusted_replay` is a count made by the caller, whose power comes from `kernel_judgments`.
  - Record in the implementation record that the tree's control D is caught by `kernel_judgments`.

### SHOULD_FIX 2: group E reaches neither the tree's error mapping nor any production load path

- **Location.** `tests/cold_replay/corruption.rs`.
  - Every E case corrupts a document's log, and each one observes the failure through `Store::text`. That is a diagnostic read compiled only under `testkit` (`store/reads.rs:308-316`).
  - No test asserts `StoreCorrupt("tree replay")` (grep over `src` and `tests`).
  - The production load sites never meet a corrupt row in a test: open (`lifecycle.rs`), the settle after a failed trial (`settlement.rs`) and `judge` (`engine.rs`).
- **Evidence.** A temporary mutation replaced `past.finish(applied, "tree replay")` with `{ applied.unwrap(); Ok(()) }` (spec control E, tree path only). All 18 `cold_replay` tests and `group_f_1k` still pass.
- **Inferred, not run:** I did not run this mutation on the full suite. That no existing suite catches it rests on a grep: no test writes a corrupt tree `dag_log` row that reaches the kernel.
- **Behaviour is correct today.** I added two temporary tests to `corruption.rs` and then reverted it (SHA-256 checked):
  - a tree row with a missing parent makes `Store::open` answer `Err(StoreCorrupt("tree replay"))`;
  - an append on a corrupt document answers `Err(StoreCorrupt("text replay"))`.
- **Impact.** Spec E ("each through a real store … never a panic") and negative control E hold only for the text kernel and only on a test-only read path. A regression in `load_tree`'s mapping, or in the `judge` site, would go unnoticed.
- **Smallest repair.** Add two E cases:
  - a corrupt tree row (missing parent, or a `Revert` naming a primary move) that reaches the kernel, asserting `Store::open` answers `StoreCorrupt("tree replay")`;
  - one text case through `deliver` (the `judge` site), asserting `StoreCorrupt("text replay")`.

### NEEDS_VERIFICATION 3: after a failed append, later calls answer `StoreStopped`, not `StoreCorrupt`

- **Location.** Spec E: "After each, a later read or append on the same store answers `StoreCorrupt` too". Code: `store/mod.rs` `run_delivery` sets `stopped = result.is_err()`.
- **Observed** in the temporary test: `first=Err(StoreCorrupt("text replay")) second=Err(StoreStopped) read=Err(StoreStopped)`. On the read path, both reads answer `StoreCorrupt`, which is what the E tests check.
- **Impact.** This is a question of how to read the spec, not a bug. It is P2a's existing handle behaviour, and the host's stop on `StoreCorrupt` belongs to P2d.
- **Repair.** Either state in the implementation record that the "later … append" clause is met by the handle stopping (`StoreStopped`), or test it as such.

### NICE_TO_HAVE 4: the new tests never need a correct `false` membership answer on a load that succeeds

- **Location.**
  - Group D's membership questions (text 2, tree 3) all answer `true`. I derived the counts from the `k*` rule and they match the pinned 2/3 and 3/4.
  - `trusted_corrupt_revert_outside_past` still ends in `"text replay"` when the source answers wrongly, because the Revert then fails later, in materialization.
- **Evidence.** A temporary mutation made `IndexedReplayPast::contains` always answer `Ok(true)`. All `cold_replay` tests and `group_f_1k` pass. The existing P3 store suite catches it: `store_cases::p3_store_1`, `_3`, `_5` and `_7` fail (full release run, 809 s).
- **Index::L for Index::R.** Swapping in `Index::L` fails only `trusted_corrupt_missing_r_row`. The test removes only the R row, so under L no error occurs: the read answers `Ok(Some("x"))`. `trusted_corrupt_revert_outside_past`, whose op names the target only in `auth_deps`, still passes. I did not run the full suite with this swap.
- **Repair.** Add to group D's history an op that shares the undone intent key on a concurrent branch, so the `Undo`'s cover has a candidate outside its past (a correct `false`). The differential against `apply` then has power on the membership source.

### NICE_TO_HAVE 5: a missing or non-admitted `ops` record becomes a silent `false`

- **Location.** `reach/disk.rs` `Query::member`: `record(&target)` that is not `Admitted` returns `Ok(false)`.
- **Mechanism.** On a load, every candidate the kernel asks about is already registered from `dag_log`. A missing or non-`Admitted` primary record is therefore corruption, but it reaches the kernel as a membership answer. For an `Undo` that is a smaller cover, which may load `Ok`. It is not an index row, so it is outside the letter of "a missing index row is `StoreCorrupt`". It is in the same class as owner item 4 ("a corrupt index row that still reads").
- **Repair.** Record it under the same limit, or have `IndexedReplayPast` treat "registered but not admitted" as `StoreCorrupt`. Do not change `member` itself: that would change P2b's probe answers.

### NICE_TO_HAVE 6: `IndexedReplayPast::finish` can drop a stored error

- **Location.** `store/replay.rs:498-503`. If `contains` stored an error but the kernel answered `Ok`, `finish` returns `Ok` and the error is lost.
- **Mechanism.** This is safe today only because the kernel propagates `?` (checked in `egwalker.rs` `Past::contains` and `moveop.rs` `cover` / `check_revert`).
- **Repair.** One line: `if let Some(e) = self.error { return Err(e) }` before the mapping.

### NICE_TO_HAVE 7: the primary-state read of each question is not recorded

`replay_past_read` sums only `op_rows + node_rows`. That is consistent with P2b's definition, which counts the primary read apart. Still, the per-question primary-state read (`QueryWork.primary_states`) is not recorded anywhere for loads, so a load's cost is understated.

### Observations (not findings against this diff)

- **The commit alone fails one existing test.** At `bf747686c`, `reachability::group_c_shadow_has_no_effect_on_a3_counters` fails: it asserts `kernel_replay == 1` and gets 0. `context-claude.diff` fixes it, and the expectation change is justified: P2b recorded kernel replay for P2c-1 to gate at 0. The two must land together. The spec's "pass unchanged" therefore has one documented exception.
- **Open now reads a derived table.** Opening a store reads `reach_R_*` for every tree `Undo` and `Revert`, so damage there now makes `Store::open` fail. That damage stays recoverable. In a temporary test I removed the R row of a tree `Undo`'s cover candidate: `Store::open` answered `StoreCorrupt("reach_R_op")`, then `Store::recover_derived` (P2b's recovery entry, which needs no open handle) rebuilt the index, and the next open succeeded. Worth one line in the record.
- **The open site changed slightly.** `lifecycle.rs` now wraps open's load in `observations.load` under `testkit`, and `Options` gained a `testkit`-only `a3_counting`. This is instrumentation only; the build without `testkit` is unchanged. The spec says the call sites do not change, so the record should mention it. No other crate in the workspace builds `Options`.

## Checked and found conformant

1. **Spec tables.**
   - Decoding is the prefix, the version dispatch (simulated version included), `parse` and the `OpId`. No `check_static` runs (`decode.rs` `parse_admitted`; `lifecycle.rs` `Decoder::admitted`).
   - `text_event` and `tree_event` check the payload kind; the `seq` and target check remains; totals use checked addition; `docs.next_seq` is checked.
   - `Limits` is removed from the load.
   - `decode_kept` is kept in settle, the probes, rebuild, identity and reads.
   - `decode_body` and `check_static` behave as before; the counter hook is `testkit` and `store` only.
2. **Every load site** goes through `load_text` or `load_tree`: open, the failed-trial settle, the two `testkit` reads and `judge`. Each has a positive site test with trusted replay equal to its rows (open 2, failed trial 1, read 1, judge 1).
3. **The membership source.**
   - It answers for the row's own op (constructed per row with `&d.op`), over R and `parents`.
   - It reads only the trie (`covers` and `lookup`), with no walk, in the load's transaction.
   - A missing `reach_R_op` row ends in `StoreCorrupt("reach_R_op")`, and the error is preserved through `finish`. A mutation that dropped the preserved error was caught by `trusted_corrupt_missing_r_row`.
4. **Counters.**
   - Each load scope holds one replica, so `kernel_load_counters`'s overwrite is per replica, and the sum over loads is done in `Observations::load`.
   - Both kernels' counters are taken after the load, on success and on error.
   - Control F (`decode_kept` in `log`) is caught by `stored_row_predicates` in 6 tests and in group F, and the `"."` test fails to open.
5. **Boundaries.**
   - Only `crates/deve-ledger/src/{decode.rs, store/**}` and tests change. No new dependency.
   - `cargo fmt --check` passes, and so do both `cargo tree` gates.
   - `cargo clippy -D warnings` passes for the lib with `store` only, for the lib with `store,testkit`, and for all targets with `store`.
   - `cargo check --lib --no-default-features --features store` passes.
6. **Tests.**
   - Group D: 1k and 10k pass, with undo, redo, two reverts and a concurrent branch, on the text and the tree, plus the `"."` row. The 100k case is `#[ignore]`.
   - Group E: every listed case, including the in-range last insert.
   - Group F: the gates were added to P2b's `group_f`.
   - The E and site tests are named under `trusted`.

## Commands actually run

All in the snapshot, with `CARGO_TARGET_DIR=.../p2c1-opus/target`:

- `cargo test -p deve-ledger --features store,testkit --test store_reference cold_replay`: 18 passed, 1 ignored.
- `cargo test --release -p deve-ledger --features store,testkit trusted`: 16 passed.
- `--lib group_f`: 2 passed, 1 ignored.
- **Full `cargo test -p deve-ledger --features store,testkit` (debug), with `context-claude.diff` applied temporarily:** every binary ok; store_reference 127 passed, 1 ignored (1031 s).
- **Without the context diff:** `group_c_shadow_has_no_effect_on_a3_counters` fails.
- **Cheap gates on the pristine snapshot:**
  - `cargo fmt --all --check` passes.
  - `cargo clippy --locked --workspace --all-targets -- -D warnings` passes.
  - `cargo check -p deve-ledger --lib --features testkit` passes. That is `testkit` without `store`, the configuration the `cfg(all(store, testkit))` hook must survive.
  - `cargo test --locked -p deve-ledger` (no features): every binary ok.

**Temporary edits, all reverted and checked by SHA-256:**
- the context diff;
- 9 small mutations in `engine.rs` and `replay.rs`;
- 3 temporary tests appended to `corruption.rs`.

No other file in the snapshot was touched (`find -newer`), and no proptest regression file was written.

Final SHA-256 values: `engine.rs` `6890a0de…`, `replay.rs` `a1564a93…`, `reachability/mod.rs` `c4500a0c…`, `corruption.rs` `3b1f4841…`.

## Not covered

- The kernel internals (P2c-0, merged).
- The 100k cases and the P0 position-0 measurement, which needs the pinned C2 trace.
- The release measurements' numbers.
- `cargo test --workspace`, the wasm build, and `--include-ignored`.
- `tests/cold_replay/measurements.rs`: it compiled in the release test build but was never linted (debug clippy skips it) and never run (its test is `#[ignore]`).
- The full suite with `Index::L` swapped in.
- The implementation record: negative-control records, filtered-run `--list`s and the measurements are not in this diff (NEEDS_VERIFICATION when the docs land).
- No web search: no external facts bear on this change.
