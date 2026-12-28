# P2a-1: fresh Opus review of Codex's redb backend (2026-12-06)

> Historical record. For current scope and status see [work/2-s1.md](../work/2-s1.md).

- **Under review:** branch `p2a1-redb-backend` against `af53295da`, by Codex (`gpt-6.2-sol`, xhigh).
- **Verdict: PASS / no blocker,** with 3 should-fix and 6 nice-to-have.
  - Its own differential: 144 random histories with small limits, raises, batches, a reopen after every step, redelivery and a final rebuild, all equal to the reference.
  - Seven mutations of its own; three of Codex's negative controls re-run.
- **Disposition:** F1–F3 and N2, N4 and N6 were sent back to Codex. F1's wrong-verdict case and N1 are recorded for P2d. N3 and N5 are noted in the implementation record.
- **Paths:** redacted.

## Review (verbatim)

## P2a-1 review: the redb backend (Opus, cross-model, adversarial)

- **Artifact:** worktree `~/gitclone/Deve-Notebook-p2a1`, branch `p2a1-redb-backend`, base `af53295da`: the uncommitted diff plus the untracked `src/store/**` and new tests. The store sources hash exactly as Codex's negative-control log records after each restore (`engine.rs` `7bf597ec…`, `commits.rs` `418db677…`, `disk.rs` `5c0339f0…`, `lifecycle.rs` `f77c05e4…`, `codec.rs` `365cc22d…`, `mod.rs` `3b0dc58b…`, `rebuild.rs` `7b11b8c2…`), so the code reviewed is the code Codex tested.
- **Contract read:** `2-p2a.md` r3 (P2a-1) and the handoff; `2-s1.md` §1–§6, §8, §10, §12 with every "Errata after D52" row; `2-s2.md` §1.4, §5.1 and its errata; D39, D50–D55.
- **Method:** a full read of `src/store/**`, of the shared-rules diff, of the reference (`ledger.rs`, `state.rs`, `views/context.rs`, `authz.rs`, `check.rs`) and of the kernel's capacity code (`deve-crdt` `egwalker.rs` `apply`/`prepare_event`, `egwalker/store.rs` `has_room`); all acceptance commands re-run; my own differential, damage probes and mutations. All of it ran on copies under the scratchpad with their own target directories. The worktree and the main checkout were not modified, and no `cargo clean` was run.

### Verdict

**PASS / no blocker.**

Two SHOULD_FIX in the code (a lost `ops` row gives a panic or a wrong recorded verdict; an O(cache) scan on every admitting commit), one SHOULD_FIX in test power (in stage 12's re-implemented accounting, no test makes parent links bind or puts a multi-byte character at a limit; two mutants survive the whole store suite), and nice-to-haves. Nothing found diverges from the reference on any path I could drive, online or after a reopen.

### Findings

#### F1. SHOULD_FIX: a lost `ops` row of an admitted op gives a panic, or a wrong recorded verdict

- **Location:** `crates/deve-ledger/src/store/engine.rs:146`, `Err(error) => (State::Rejected(kernel_rejection(error)), None)`, which calls `rules::kernel_rejection` (`rules.rs:183`, `other => unreachable!("excluded by stages 3, 5 and 7: {other}")`; `rules.rs:180`, `debug_assert!(false, …)` for `InvalidRevert`).
- **Mechanism.** The reference's claim that stage 5 and the replica invariants exclude `DuplicateEvent` and `MissingParent` rests on one in-memory structure. The store splits it over two tables: stage 5 reads `ops`, the replica is replayed from `dag_log`. `open` does not cross-check them (only `rebuild_derived` counts orphan frames), and `log()` (`engine.rs` `log`) checks `seq` contiguity and the `docs.next_seq` total but not that each replayed frame has an admitted `OpRecord` at that `seq`. So an admitted op whose `ops` row is lost while its `dag_log` row stays is "not stored" to stage 5, passes stages 7–10 on redelivery, and the kernel answers `DuplicateEvent`.
- **Counterexample (run, `review_damage.rs` on a copy):** create; deliver `g1`, `c0`, `t0` (all `New(Admitted)`); close; delete `ops[t0]` through redb; `open` succeeds; deliver `t0` again →
  `panicked at crates/deve-ledger/src/rules.rs:183:18: internal error: entered unreachable code: excluded by stages 3, 5 and 7: event op:7a3eb9b4 was already applied`.
  The same for the tree move `c0` (`op:06cc429d`).
- **Second consequence (run):** with the same lost row, a new op `t1` in `c0` whose parent is `t0` gets `Ok(New(Parked))` from the store, and the store records it `Parked`; the reference, given `g1, c0, t0, t1`, answers `New(Admitted)`. Stage 7 reads `op_state(t0) = None` and decides on it.
- **Control (run):** setting `ops[g1]`'s state byte to `3` with no reason gives `Err(StoreCorrupt("op state"))` on the next delivery, and the store then answers `Err` again (stopped), as it should.
- **Impact:** after this kind of damage the host either panics instead of reporting `StoreCorrupt` (brief item 7; S1 §9 asks the same of cold loads: `StoreCorrupt`, "never a panic"), and if a caller catches the unwind `stopped` is not latched; or it durably records a verdict the reference would not give.
- **Why SHOULD_FIX, not BLOCKER:** both need prior damage, and neither breaks the probe contract as `rules.rs` writes it: `op_state` may be `None` for a row that is not there, and a lost row is indistinguishable from a never-stored op without a cross-check of `ops` against `dag_log`, which only `rebuild_derived` does (its orphan-frame count would refuse this store).
- **Smallest repair:**
  - **The panic:** in the store's `judge` only, map every kernel error that `kernel_rejection` treats as excluded (`DuplicateEvent`, `MissingParent`, and anything other than `OutOfRange`, `EmptyUndo`, `UnknownNode`, `CapacityExceeded`) to `StoreError::StoreCorrupt("replica disagrees with ops")` before calling the shared mapping, and treat the store's `InvalidRevert` the same way. One match arm in `engine.rs`, no change to the shared rules. Add the deleted-row redelivery as a test.
  - **The wrong verdict:** nothing cheap online. Record in the spec that agreement between `ops` and `dag_log` is checked only by the rebuild, and give P2d (or P2b's full rebuild) an open-time or periodic check, for instance comparing the count of admitted `OpRecord`s with the `dag_log` row count.

#### F2. SHOULD_FIX (constant factor, inferred, not measured): every admitting commit reads the whole `delivery` table

- **Location:** `crates/deve-ledger/src/store/commits.rs:123–129` (`for row in rows[Tab::Delivery].iter()? { total += value.len() }`), run on every commit that admits.
- **Mechanism:** the cache's byte total is recomputed by iterating every retained row's value. With the default `total_bytes` of 32 MiB and a typical one-op, one-group row of 160–168 bytes, that is about 2 × 10⁵ rows, up to 32 MiB of values read inside the writer's `Durability::Immediate` transaction, per commit.
- **Impact:** commit latency grows with the cache up to the budget: an O(cache) term on the path P2d and P6 measure against S1 §5's 4 ms commit and B6's keystroke p95. Not a correctness issue.
- **Smallest repair:** scan once at `open` and keep the running total in `Store` (add the new row's length, subtract each evicted one, reset on abbreviation and rebuild). No stored byte changes. A `counters` row would also work but adds a row beyond the errata's list.

#### F3. SHOULD_FIX (test power): nothing makes parent links bind, or counts characters as scalars, in stage 12's re-implemented accounting

- **Location:** `crates/deve-ledger/src/store/engine.rs:323–360` (`Text::apply`). The store cannot use the kernel's limit, which is `testkit`-only and uniform, so it re-implements `EgWalkerText`'s `has_room` (`deve-crdt` `egwalker/store.rs:457`): events + 1, inserted Unicode scalars, own-DAG parent links (the kernel dedups parents, which a `Frontier` already is), each strictly below its limit, validity first through a trial clone. I compared the two line by line and found them equal, and two probes confirm it (below).
- **Mechanism of the gap:** events are pinned (mutant MJ, below, fails 11 tests) and characters are pinned for ASCII text (two named cases bind on them). But no test of the change makes the parent-links component bind first, or puts a multi-byte scalar at a limit. Every hold case binds on events or ASCII characters, including the one non-uniform case (`configured_limits_compare_every_component_and_raise_atomically`, chars 3 of 10/3/10).
- **Mutations (run):**
  - **MA**, `parent_links: add(self.totals.parent_links, 0)?` (links not counted): **survives** Codex's whole `store_reference` (62 of 62 pass, release, 862 s) and my 144-run differential.
  - **MB**, `TextOp::Insert { text, .. } => text.len() as u64` (bytes instead of scalars): **survives** Codex's whole `store_reference` and `store_codec` (64 of 64, debug, 768 s). Not run against my differential.
  - Both are caught by my two probes (`review_links.rs`), which pass unmutated with the store equal to the reference:
    - `parent_links_bind_first`: limit 6; in `c0`, `a` and `b` with no parents, `c` and `d` each with parents `{a, b}`, `e` with parents `{c, d}`. After `e`: 5 events, 5 characters, 6 links, so `e` is `Held(CapacityExceeded)` on links alone. Under MA the store answers `New(Admitted)`.
    - `chars_count_scalars`: limit 3; one insert of `é🙂` (2 scalars, 6 bytes) is admitted. Under MB the store answers `New(Held(CapacityExceeded))`.
- **Impact:** the code is right today, but a future change to either dimension, in the store or in the kernel's accounting, would pass the whole store suite while diverging from the reference beyond the limits, where B5 says the outcome is arrival-order dependent and only the differential can catch it.
- **Smallest repair:** add both cases to `store_cases` through the `Pair` (so they also cross a reopen), and record a negative control for each.

#### Negative controls

**Three of Codex's, re-run by me** (debug, on a copy, each its named test with `--exact`, then restored and re-hashed):

| Codex's control | Mutation | Test | Result |
|---|---|---|---|
| `holds` | `queue.pop_first()` → `queue.pop_last()` (`engine.rs`) | `holds::ops_woken_together_take_the_room_in_op_id_order` | fails (exit 101), at the `Pair`'s `delivery` row comparison (`persistent/mod.rs:272`) |
| `commit-order` | `for id in &self.ids` → `self.ids.iter().rev()` (`commits.rs`) | `store_cases::delivery::batch_park_then_wake_then_duplicate_has_one_admitting_commit` | fails (exit 101), same place |
| `rebuild` | `level.filter(\|_\| false)` in the rebuild's projection (`rebuild.rs`) | `store_cases::retained_level_and_author_are_used_after_rebuild` | fails (exit 101): `rebuild_derived` returns `StoreCorrupt("missing control level")` |

All three reproduce Codex's record. I did not re-run the other fourteen, but the log shows every one of the 17 mutants ending with `Exit code: 101`, each followed by a restore hash that matches the reviewed file. The `no-clock` mutant's first run exited 0; Codex then strengthened the test and re-ran it, and the log keeps both runs.

**My own mutants:**

| Mutant | Change | Caught by (Codex's tests, release, restricted to the non-heavy groups unless noted) |
|---|---|---|
| MA | parent links not counted (`engine.rs` `Text::apply`) | nothing in Codex's full suite; my `parent_links_bind_first` |
| MB | characters counted as bytes | nothing in Codex's full suite; my `chars_count_scalars` |
| MC | a commit's heads read after the op's own projection instead of before (`admit`: `commit.admission` moved after `project_admission`) | 32 tests, e.g. `holds::raise_runs_one_work_list_in_op_id_order`, `scenarios::out_of_range_is_recorded`, at the `Pair`'s `delivery {n}` byte comparison (`persistent/mod.rs:272`) |
| MD | `waiting` rows kept when their dependency becomes terminal (`wake`) | `store_cases::depends_on_held_becomes_parked_on_raise`, `fixtures::fixture_reverse_order`, `randomized_batches_reopen` (`compare_derived`, `persistent/mod.rs:455`) |
| MK | a raise clears holds in memory but leaves `docs.held` on disk | 6 tests, e.g. `holds::raise_without_room_holds_again`, `holds::three_level_case` |
| ME | the rebuild drops `docs.held` | one test only: `store_cases::raise_needs_two_more_units_and_restores_empty_hold`, the only rebuild while a document holds (`persistent/mod.rs:455`) |
| MJ | `next < limit` → `next <= limit` (first illegal total off by one) | 11 tests, e.g. `holds::raise_runs_one_work_list_in_op_id_order`, `holds::ops_woken_together_take_the_room_in_op_id_order` |


#### NICE_TO_HAVE

- **N1. Replicas are rebuilt per transaction.** `Engine::docs` lives for one transaction (`engine.rs:51`), so every delivery transaction replays each touched document's whole `dag_log` through the kernel; `snapshot()` and `text()` do the same. That is within P2a's §8 ("built on demand"), and P2d owns the budgets, but a stream of single-frame deliveries into one long document costs O(document) each. **Repair:** record it in P2a's implementation record as a known cost for P2d's replica cache.
- **N2. The `fixtures` negative control is shallow.** Codex's mutant (`Parked` written with a reason) is caught by `OpRecord::decode`'s own validation (`StoreCorrupt("op state")`), not by a comparison with the reference. It is real, and other groups' controls are differential (holds, p3, b7, spike5, random, commit order), so this is only a weaker witness for that group. **Repair:** pick a fixtures-path mutant that decodes cleanly, such as dropping the `grants_by_grantee` write in `project_admission`, so that `compare_derived` or the reference comparison catches it.
- **N3. The supported versions are not persisted.** A reopen that omits a simulated version under which ops were stored fails as `StoreCorrupt("stored op body")` (in `load_tree` or on the next re-judgment), a configuration error reported as corruption. `testkit` only today, since production supports 1 alone. **Repair:** map a stored body whose version is outside the configured set to a distinct error, or note it in the API docs.
- **N4. The codec test hardcodes `SigningReason::Revoked`** (`tests/store_codec.rs`, `detail()`, tag 19) instead of reading the vector's `reason`. Harmless now (vectors 4 and X6 both use 1), but a future vector with reason 2 or 3 would fail for the test's reason, not the codec's. **Repair:** read `detail.reason` and map 1, 2, 3.
- **N5. Two existing test-support files changed:** `tests/harness/mod.rs` and `tests/support/mod.rs` switch `crate::common` to `super::common`, so they can be nested under `store_reference.rs`. Behaviour is unchanged (the reference suite passes, `--include-ignored` included), but it should be recorded, since the handoff asked for existing tests unchanged. **Repair:** note it in the implementation record.
- **N6. "Hand-derived" commit values are reference-derived.** The A-then-B, B-then-A and one-batch case checks each `delivery` row against bytes the `Pair` computes from the reference's admissions and heads, not literal constants as `2-p2a.md` words it. That derivation is independent of the store's code, so the evidence holds; only the abbreviation and age cases use literal bytes. **Repair:** either add the three histories' row-4 and row-5 op lists as literal `OpId` sequences, or reword the spec to "values derived from the reference".

#### NEEDS_VERIFICATION

- **Linux and lock-less file systems.** The lock probe (`lifecycle.rs` `connect`) follows S1 §1 and its errata exactly and is exercised on macOS (`StoreLocked` for a second opener, races). Linux, NFS and the both-unsupported path are P6's; not run here. **Repair:** none now; P6's planned Linux run in the D40 container.

### What I checked, by the brief's priorities

Each item: **verified** (read and run), **inferred** (read, not run), or **unverified**.

#### 1. Primary data (verified)

Against S1 §3 with the errata, as encoded (`disk.rs`, `bytes.rs`, `lifecycle.rs` `initialize`, `engine.rs`):

| Table | Key | Value | Result |
|---|---|---|---|
| `meta` | bare UTF-8 name | `schema` `01‖u32 1`; `descriptor` `01‖root_key‖nonce`; `repo` `01‖RepoId`; `limits` `01‖u64 events‖u64 chars‖u64 parent_links` | matches |
| `ops` | `OpId` | `01‖state‖option<str reason>‖u16 rules‖u8 kind‖u8 creates‖dag[33]‖branch[16]‖option<u64 seq>‖option<u64 received>`; reason = `Hold::name`/`Rejection::name`, present exactly for held and rejected; `seq` present exactly for admitted (decoder enforces both) | matches |
| `dag_log` | `dag[33]‖seq u64 BE` | `01‖frame`, the incoming wire as first kept (`parse_frame` is exact, so wire = `u32 len‖body‖sig`) | matches |
| `pending_frames` | `OpId` | `01‖frame`, for parked, held and rejected (7–11) ops | matches |
| `requests`, `request_chunks`, `rejected_seen`, `aliases` | — | created empty at `create`; never written by delivery, raise or rebuild; written only by the `testkit` `write_test_record` | matches S1 §2 |

- **The move on admission is atomic and at the right `seq`:** `settle` (`engine.rs`) writes `dag_log[(dag, seq)]` from the pending frame's bytes, removes `pending_frames[id]` and rewrites `ops[id]` with `seq` in the same write transaction. `seq` is `docs.next_seq` for a document and the last `dag_log` key + 1 for the tree and the repository. My differential checks after every step and every reopen that each DAG's `dag_log` keys run 0, 1, 2… with no gap, that the `(seq, OpId)` lists equal the reference's `admissions()` per DAG, that every `OpRecord.seq` names its own row, and that `pending_frames` holds exactly the non-admitted ops with their kept signatures.
- Derived values as built: `docs` `01‖u64 next_seq‖u8 held`, row present iff `next_seq > 0 ∨ held` (online in `DocRow::put`, and in the rebuild); `control_levels` `01‖author‖level`; `waiting`, `grants_by_grantee`, `revocations_by_grant`, `heads` unit-valued; `counters` the four named rows; `delivery` `01‖form‖fp‖option<u64>` then, for a full row, `list<OpId>‖list<(dag, branch, list<OpId>)>` with groups sorted by raw bytes and empty groups written. All match the errata.

#### 2. Equal to the reference (verified)

- **Codex's suite** (re-run, below) routes `ledger_holds`, `ledger_scenarios`, `repo_rewrite`, `spike5_xa`, `vectors_b7`, the fixture orders and `p3_arrival_order`'s default histories through `persistent::Pair`, which after every step and after a reopen compares the `Response`s, the snapshot, `ops()`, every per-op query, `dag_log` and `ops` bytes, `pending_frames`, `next_commit` and the full `delivery` row (ops, heads before, fingerprint). I read the `Pair`: it can fail on each of those.
- **My own differential** (`review_diff.rs`, written independently of the `Pair`; it does not use it): 144 runs, P3 histories 0–23 × delivery orders 0–5, all three configurations (default, simulated, upgrade mid-run with a reopen naming the simulated version). Per run: a uniform limit drawn from {3, 4, 6, 9, 14, `u32::MAX`}, random raises of 1–3 units (the reference's `set_capacity_limit` + `raise_limits`, the store's reopen with higher limits), batches of 1–6 frames through `deliver` or `deliver_batch`, a reopen after every step, re-delivery of an earlier frame after the reopen at random, a final raise to `u32::MAX`, then `rebuild_derived` and a reopen. Compared directly against the reference: responses, `snapshot()`, per-DAG `(seq, OpId)` from `dag_log` against `admissions()`, `ops()`, `pending_frames`, every `OpRecord.seq`, `next_commit` (no number without an admission, +1 otherwise), each admitting step's `delivery` op list against the reference's admissions over the step, and the rows of `waiting`, `grants_by_grantee`, `revocations_by_grant`, `control_levels` and `docs`.
  - **Coverage of the run:** 37 direct `CapacityExceeded` holds, 83 `DependsOnHeld`, 353 raises of which 18 admitted, 514 steps that admitted more than one op, 463 steps in which a parked op was woken and admitted.
  - **Result:** all pass (debug 232 s; release 122 s). It does not catch mutant MA (F3): in none of these runs does the parent-links component decide an outcome.
- **Shared rules unchanged** (verified): `rules::before_apply` runs stage 7 → 8 → 9 → 10 → the move pre-check, as `judge` and `apply_tree` did. The move pre-check now runs for any `Move` payload rather than inside `apply_tree`, which is equivalent because stage 3 binds `Move` to the tree (`check.rs:41`). The `admissions` accessor is pushed in `Store::set_state` on the one transition to `Admitted` that every admission goes through. The reference's whole suite passes with `--include-ignored` (110, `p3_heavy` included), the workspace suite passes, and the P2a-0 follow-ups (`p2a_shared_rules.rs`) are present and pass.

#### 3. Transactions and crash windows (inferred from the code; the commit-error case verified by Codex's test, which I re-ran)

- **One write transaction per step:** a delivery or a batch (`run_delivery`) writes `ops`, `dag_log`, `pending_frames`, every derived row, the commit number and the `delivery` row, then commits at `Durability::Immediate`; the open-time raise (`engine.rs` `raise`: limits, holds cleared, the one `OpId`-ordered list, the commit) is one transaction; the rebuild is one; `create` commits `meta` and the counters in the temporary store's first transaction. A transaction that admits nothing takes no number (`Commit::write` returns early) and, if it changed nothing, is dropped uncommitted.
- **A commit error stops the store:** `run_delivery` latches `stopped` on any error, commit included, and every later call returns `StoreStopped` (`delivery_commit_error_latches_the_store`, injected `sync_data` failure). `rebuild_derived` and `write_test_record` latch on a commit error too; their other errors abort a transaction that changed no memory.
- **No half-built derived tables:** derived rows commit with their primary rows; the rebuild deletes and rebuilds them in one transaction; an open reads them as committed. A crash in the raise leaves the old limits in `meta`, so the next open re-runs it.
- **Create and open** follow S1 §1: publication lock (`.ledger.redb.lock`, blocking `flock`); leftover `.ledger.redb.<16 hex>.tmp` removed by `create` only; `StoreMissing` before anything but the lock file exists; directory fsync; zero-byte file refused before redb touches it; the lock probe is redb's own `try_lock_range(Unbounded, Unbounded)` and `unlock_range` on the very `FileBackend` then given to `Builder::create_with_backend` (64 MiB cache); `Ok(false)` → `StoreLocked`, any error → `LocksUnsupported`; the publication lock is held until redb has the file; publication by `hard_link`, temp unlinked, directory fsynced. Kill points (temp only; link without unlink; link without the directory fsync) each recover through the next `create` or the open's fsync. Kill tests themselves are P2d's.

#### 4. Codec (verified)

- `encode` takes a typed `RequestRecord` built from each vector's `inputs`; the expected bytes are only compared. For vectors 7 and X5, whose JSON omits the long hex, the test rebuilds the expected pages from the published fixture rule and copies the expected fingerprint into the expected header, but separately asserts the codec's own fingerprint against the JSON, and the fingerprint covers every page, so a page mismatch still fails. I did not read `gen_record_vectors.py`.
- All 19 records match (re-run). The codec also canonicalizes on decode (re-encode and compare), checks page layout, page counts and the stored fingerprint, and the size-bound check reproduces each vector's `actual`, `per_element_bound` and `total_bound`, the 699-byte counterexample included.

#### 5. Probe contract (verified for read damage; F1 for missing rows)

`op_state` and `header` return `None` only for a missing `ops` row and `Err` for any undecodable one; `grant` is `None` only when the stored header is not a `Grant`, and `Err` when the frame fails or disagrees; `retained_control_level` is never `None` (missing row → `StoreCorrupt`), and is called only for admitted control targets; `created_in_replay` errors if a replay member has no header. Every walk decodes each member's kept frame and checks its `OpId`. All store errors abort the transaction and stop the store. My damage probe of a corrupted state byte confirms the `Err` path.

#### 6. Gates (verified, re-run by me on an exact copy of the worktree, own target directory)

| Command | Exit | Result |
|---|---|---|
| `cargo fmt --all --check` | 0 | clean |
| `cargo clippy --locked --workspace --all-targets -- -D warnings` | 0 | clean |
| `cargo test --locked --workspace` | 0 | 519 passed, 0 failed, 4 ignored (P2a-0's 517 plus the two `p2a_shared_rules` tests) |
| `cargo test --locked -p deve-ledger -- --include-ignored` | 0 | 110 passed, `p3_heavy` included |
| `cargo build --locked -p deve-model --target wasm32-unknown-unknown` | 0 | builds |
| `cargo clippy --locked -p deve-ledger --all-targets --features store -- -D warnings` | 0 | clean |
| `cargo check --locked -p deve-ledger --lib --no-default-features --features store` | 0 | builds |
| `cargo test --locked -p deve-ledger --features store,testkit` | 0 | 174 passed, 0 failed, 1 ignored (`p3_heavy`); `store_reference` 62 passed in 1,279 s; `store_codec` 2 passed, 19 records matched |
| the `cargo tree … --features store … testkit` check, with `pipefail` | 0 | `store` turns on no `testkit` |
| the `cargo tree … -e normal,build … redb` check, with `pipefail` | 0 | no `redb` in the default build |

The counts of the three test commands (`03`, `04`, `08`) equal those in Codex's `target/p2a1-acceptance` logs. My logs: `<scratch>/rv/gates/`.

### Not covered

- **Crash and kill injection** (P2d): the crash windows in §3 are argued from the code, not killed. redb's repair after a kill was not exercised.
- **Linux, NFS, lock-less file systems** (P6), and Windows.
- **Measurements:** F2's cost is inferred from the code; no latency, memory or redb-page numbers were taken.
- **Non-uniform limits against the reference:** the reference has one uniform limit, so per-component raises are covered only by Codex's named case and by reading.
- **`p3_heavy` through the store** (the spec leaves it reference-only), the 4 ms writer-slice cut beyond Codex's case, and `deliver_queued` under a differential.
- **Damage** beyond my four probes: a lying header, a swapped `dag_log` row, a damaged `delivery` or `counters` row were reasoned about, not injected.
- **The codec** beyond the vectors and Codex's round trips: no fuzzing of the decoder.

### Reviewer's artifacts (scratchpad, not in the repository)

- My differential: `<scratch>/rv/hold/review_diff.rs`
- The two accounting probes: `<scratch>/rv/hold/review_links.rs`
- The damage probes: `<scratch>/rv/wt2/crates/deve-ledger/tests/review_damage.rs`
- Mutation logs: `<scratch>/rv/mut/` (MA, MC, MD, MK, ME, MJ in release on one copy; MB and Codex's three re-run controls, `codex-*.log`, in debug on another). Every mutated file was restored, and its hash re-checked equal to the worktree's. `git status` of the worktree is unchanged from the start of the review.
