# P2c-0 core: fresh Opus adversarial review

> Historical record. For current scope and status see [work/2-s1.md](../work/2-s1.md).

Reviewer: a fresh Opus subagent (general-purpose, model opus, effort high), from a neutral brief. Under review: the Codex-authored product change `ab5c8011a..8a837a4b0` (commits `d15109b07`, `8a837a4b0`), the trusted replay entry in `crates/deve-crdt`. Cross-model: the author is Codex (gpt-6.2-sol), the reviewer Claude Opus. Run on a snapshot with its own target directory, 2026-12-07. Verbatim report below.

---

**Verdict: PASS, no blocker.** I tried to break `apply_admitted` five ways: panics, changes to `apply`, hidden walks or judgments, state leaking after `Err`, and unsound `Ok` results. None of them broke it, in debug or release.

## What I checked, and how

**1. Panics still reachable from the entry.** I listed every remaining `expect`, `unwrap`, `unreachable!`, `assert`, index and unchecked arithmetic in `egwalker.rs`, `walker.rs`, `control.rs`, `store.rs`, `doc.rs`, `seq.rs` and `moveop.rs`.
- **Converted to `LogCorrupt`:** every point the spec lists, plus several defensive ones:
  - the prepare and effect flips, `count_targets`, `contribute`, `shift` (now an error in release builds too), `move_to`, `lookup`, `split_*`, `event_of_char`, `try_rec`/`try_ctl`, `Counts::get`/`set`;
  - the `locate` step that tells the end from past the end (`seq.rs:230`);
  - ID registration (`store.rs:706`), the tree `register`, `is_ancestor`, and the tree Lamport guards for cover moves and `Revert` targets.
- **What is left on the entry's path** only reads store indices the store produced itself (`Store::low`, `parents`, `id`, `control_at`, `walker.pool[t]`), or is capacity-bounded (`to_u32`, `Key::plus`, `chars_start + len`), or is an internal B-tree invariant (`seq.rs:634`).
- **Termination:**
  - `climb` and `climb_stop_by_walk` gained strict-decrease guards (`walker.rs:1510`, `1902`);
  - tree `propagate` terminates through the Lamport guards;
  - `diff` and the text propagation only ever move to lower indices;
  - the ID index's probe loop always finds an empty slot, because the table is at most 3/4 full.

**2. `apply` mode matches the baseline.** I compared the checks and their order line by line against `ab5c8011a`, text and tree; they are identical. The `IdIndex` resize threshold is equivalent for the power-of-two capacities it uses. In `apply` mode the new `Materialize` errors are only reachable from a broken replica invariant. Most of them replace former `debug_assert`s.

**3. Walks, judgments and the `k*` boundary.**
- Every `metrics.judgment()` sits behind `admission`.
- `reaches_all`, the text cover and `Revert` walks, `in_past` and `past_from` run only when no past is supplied.
- The text entry asks `past` only when `i >= floor` (`egwalker.rs:1433`). That is "at or above `k*`", the same cut `apply`'s `Past` uses.
- The tree entry asks about every cover candidate, and about every `Revert` target after its control lookup.

**4. State after `Err`.** Nothing escapes the replica. The counters are per replica and restored by `run`, the `lookups` atomic is per store, and `past` belongs to the caller.

**5. Soundness after `Ok`.** With an exact past, both modes run the same code. The text entry then accepts exactly the events `apply` accepts; my fuzz's exact-past, unmutated runs had zero refusals. The tree differs only in the dropped V4 causal check, which the creator-Lamport guard backs.

## Findings
- **NICE_TO_HAVE** — comments that are now wrong:
  - `egwalker.rs:1144` says "Nothing fails here."
  - `egwalker.rs:1303` and `1330` say "Validated: nothing below fails."
  - `moveop.rs:177` says "where no step can fail".

  In entry mode each of these steps can return `LogCorrupt`. Repair: reword each to "unreachable in `apply` mode; `LogCorrupt` in the entry".
- **NICE_TO_HAVE** — `walker.rs:793–800`: `shift` now refuses a moving op with a non-zero prepare count for control ops too; the baseline's `debug_assert` deliberately left control ops out. I believe this is unreachable for valid states: the prepare version only gains or loses ancestors before descendants, so no op listing a control op can be in it while that op moves. The full suites, including the exhaustive ones, and my fuzz agree. Repair: a one-line comment giving that argument.
- **NICE_TO_HAVE** — `egwalker.rs:527` and `moveop.rs:255`: `past: &mut impl ReplayPast` cannot take `&mut dyn ReplayPast`. Adding `?Sized` would help P2c-1 if it wants dynamic dispatch.
- **NICE_TO_HAVE** — `replay.rs:58`: a membership error passes through `past`'s own `LogCorrupt` unchanged, so its `event` field is whatever `past` set rather than the event being replayed.
- **NICE_TO_HAVE** — the spec says "existing suites pass untouched", but unit tests inside the product files were edited. The edits are mechanical (`.unwrap()` on the new `Result`s, and a test-only `Seq::find`); no assertion changed, and the integration suites are untouched.

## Commands and results (snapshot, separate target dir)
- `cargo test --locked -p deve-crdt --all-features` (debug): exit 0. 12 test binaries all `ok`, including the 33 `trusted` tests; 2 tests are `#[ignore]` by design (a U11 bound and a timing test).
- `cargo test --locked --release -p deve-crdt --all-features trusted`: exit 0, 33 passed.
- Clippy with `-D warnings` passed in three configurations: `--all-targets`, `--all-targets --all-features`, and `--lib` without `testkit`. `cargo fmt --all --check` and `cargo build -p deve-crdt --target wasm32-unknown-unknown` also exit 0.
- **My own fuzz** (`zz_opus_fuzz.rs`):
  - **Pasts:** six kinds — exact, 5% flips, 30% flips, always true, spurious true, coin flip.
  - **Corrupt events:** random parent subsets, positions and lengths near the boundary, re-targeted `Undo`s and `Revert`s, duplicate IDs, kind swaps.
  - **Orders and replicas:** random causal orders, on optimized, unoptimized and node-capacity-3 replicas.
  - **After every exact-past `Ok`:** reads, `check_invariants`, and three later `apply` calls.

  Debug, 150 seeds: about 84k tree and 99k text entry calls. Release, 1,500 seeds: about 840k tree and 996k text calls. No panics, no invariant failures, no exact-valid refusals. The fuzz file is now removed from the snapshot; a copy is at `/private/tmp/claude-501/s/505631173050/scratchpad/p2c-opus-scratch/zz_opus_fuzz.rs`.

## Not covered
- I did not compare replica sizes without `testkit` at runtime; the fields are `#[cfg]`-gated, so they are unchanged by construction.
- I did not run `--include-ignored` (the U11 bound).
- I did not write unit tests on hand-built inconsistent state for the defensive points.
- I did not review the test code, or anything in P2c-1 / `deve-ledger`.
- The advisor call timed out; this verdict is mine alone.
