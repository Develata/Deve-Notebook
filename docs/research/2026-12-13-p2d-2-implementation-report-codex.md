# P2d-2: Codex's implementation report

> Historical record. For current scope and status see [work/2-s1.md](../work/2-s1.md).

Codex (`gpt-6.2-sol`, xhigh), continuation run on branch `p2d-store`, 2026-12-12, from base `ba89b01b4`; the state it describes is commit `183335a59`, before the review fixes (`cd26576ec`, summarized at the end). Kept verbatim from Codex's report, sections "I1 and A1" through "Debug and release result lines"; its appended command transcripts are omitted. Counts, timings and control results are Codex's; the acceptance results were re-run by Claude (the spec's implementation record says which). Referenced from `docs/work/2-p2d.md`, "Implementation record", "P2d-2".


The P2d-2 working-tree increment passes **24/24** requested acceptance commands. Each of the 33 hot and integrity cases passes in debug and release.

All requested acceptance commands have exited.

The repository baseline is `ba89b01b4`. The tests ran on Darwin arm64 with Rust 1.97. Cargo used overflow checks in the test profile and disabled them in release. The profile and environment inspection found no overflow-check override. The timed hot runs used `RUST_TEST_NOCAPTURE=1` with four test threads. Cargo tree pipelines used `pipefail`. The pinned C2 trace is checked by its separate release-only receipt, with SHA-256 in the environment log.

## I1 and A1 — checked first judgments

The increment is the working-tree diff from `ba89b01b4482470618dfdc626214111e1ecab082` on `p2d-store`. The earlier run supplied the checked dispatch, integrity paths, cache, measurement entries, test seams and initial fixtures. This continuation audited those paths, preserved read snapshots across a concurrent stop, restored the original per-step reopen coverage, added warm P2b group F runs and a no-visible-change tree continuation against the reference ledger, and ran the verification below.

- `store/engine.rs:195` is the dispatch point. A tree event goes to `MoveTree::apply_checked`. A text event reaches `Text::apply_checked` at `engine.rs:561` and goes to `EgWalkerText::apply_checked` or `apply_reporting_checked` for an observed document. Repository events have no kernel. A kernel refusal follows the existing rejection mapping. An outer `LogCorrupt` discards the replica and `store/replay.rs:35` maps it to the text or tree judgment label. A saved R lookup error takes priority. With testkit A3 observation enabled, the hook records the original kernel error.
- Pre-admission `IndexedReplayPast` is valid. The new-op path calls `judge` before writing the op's primary record or index projection. `store/reach/disk.rs:322` fetches the registered candidate's state and R row, then uses the direct-parent shortcut or inspects parent R rows and the required trie nodes. It never reads the being-judged event's own R row. The cut matches the rules' `in_replay_past`. The chain, forked Undo cover and cross-fork V4 fixtures exercise that order on signed frames.
- `store/testkit.rs:359` takes the difference of the cumulative counters around each kernel dispatch: `cover`, `revert`, `v4` and the debug `oracle`. The scope records judgment questions, logical R op-row and node-row reads and the event/candidate trace. P2b's shadow oracle is outside the gate. Ordinary kernel paths can walk text covers and Reverts, tree V4 and Reverts, and `latest_critical` can run the debug `reaches_all` oracle. Checked dispatch never calls those walks.
- A3 gates stage reruns, store walk visits, stored-row predicates, ordinary kernel replay, and judgment walk steps at zero. At most the named grant frame is read per judgment. A hot append asserts one checkout and zero trusted replay or document log reads. The original cold group F P1 comparison and the warm group F tests share the signed stream and the work assertions for repository, tree and document appends, 12 wake-ups and the repository anchor.

## I3, I4 and I5 — integrity and the stop

**I3.** Strict R membership is exclusive to `IndexedReplayPast`. The existing primary lookup returns `StoreCorrupt("replay candidate")` for a registered candidate whose primary record is absent, parked, held or rejected. An admitted candidate still requires its R row, including on the shortcut. Ordinary membership returns false for all four unavailable states. The fixture asks the ordinary probe before replay, asserts the exact strict question and primary read, and then sees `StoreStopped`.

**I4.** `store/lifecycle.rs:89` calls `disk::check_frame_count` in the original open read transaction after binding, table and limits checks and before loading or raising. `disk.rs:130` compares `ops.len()` with the checked sum of `dag_log.len()` and `pending_frames.len()`. redb 5.0.0 reads each B-tree root's stored length, using zero for an absent root. The count reads no application rows.

The identity follows from the write paths. Pre-retention refusals and duplicate delivery return before inserting. `engine::deliver_bound` writes one kept frame into `dag_log` for admission or `pending_frames` for a retained parked, held or rejected op, and inserts one primary record. `Engine::settle` moves a pending frame to the log and updates the same record atomically. Savepoint restore rolls back both frame and primary changes and records the request's outcome and request bookkeeping. Rebuild projects primary rows into derived tables. At the point of use, the stage 7 context in `store/probes.rs:212` checks either L or R for a missing record and returns `StoreCorrupt("ops record")`. A compensating pair can pass the count. The missing record can be detected at stage 7 if a dependent asks. The opt-in audit at `store/rebuild.rs:121` shares rebuild's per-ID record, frame and header checks, verifies orphans and enforces `0..count` per DAG. Tests cover lost, extra and compensating primary rows, a healthy one-frame DAG at sequence zero and the paired move to sequence one, which passes the rebuild's per-ID check.

**I5.** `store/stop.rs` holds the set-only `AtomicBool`. `Store::write_exit` calls the same setter used by reads. `reads.rs` admits direct store reads once, so an opened snapshot can finish after a concurrent stop. Each call on a previously obtained `ReadView` admits independently. The new concurrency test proves both sides.

| Case | Result |
|---|---|
| Delivery, settlement, load or read meets typed corruption | The discovering operation returns `StoreCorrupt`. Later service calls return `StoreStopped`. This includes request status and pages, identity reads and previously obtained views. |
| Other delivery or settlement error | Returns the original error and stops. Commit and pre-commit fault cases retry successfully after reopen. |
| Rebuild's primary corruption before commit | Returns `StoreCorrupt` and stops. |
| Rebuild's ordinary pre-commit error | The same handle remains usable with the old derived and hot state. |
| Rebuild commit error or tree reload failure after commit | Both stop, including an error after the derived commit is durable. |
| Open meets corruption | Returns the error without a handle. |
| Concurrent read stops during a successful delivery or settlement | The writer returns its committed success and leaves the stop set. |
| Metadata accessors, close and oversized batch | Metadata accessors and close retain their behavior. An oversized batch returns `BatchTooLarge` even after stop. |

Ten second-read expectations moved to `StoreStopped`: `trusted_corrupt_truncated_frame`, `trusted_corrupt_body_grammar`, `trusted_corrupt_wrong_dag`, `trusted_corrupt_seq_gap`, `trusted_corrupt_missing_parent`, `trusted_corrupt_delete_past_end`, `trusted_corrupt_revert_primary`, `trusted_corrupt_revert_outside_past`, `trusted_corrupt_missing_r_row` and `trusted_corrupt_extra_row`. The first error retains its exact reason. The outside-past Revert and missing-R-row counters each expect one question and one R read, since the second read never loads. The legacy P2b damaged-probe case uses a fresh handle to test its second independent fault. The legacy P2e page-isolation test reads all unaffected pages before the bad page. The old admitted-redelivery test injects the same corruption after open, so it still reaches the write guard. The open count has its own loss test.

## Hot replicas

`Store` owns `Hot` in `store/hot.rs`. A HashMap maps each document to a use ticket. A BTreeMap orders tickets from least to most recent. The engine temporarily borrows the cache, moves a document's `Text` out on first use and loads from its own rows on a miss. The working map tracks the last use within the transaction and any successful apply. The engine hands back eligible replicas in least-to-most-recent order. Reads stay cold and leave cache order intact.

| Exit | Replica treatment |
|---|---|
| Successful commit | Publish returned replicas as most recent and evict oldest entries until the charge fits. Drop any entry that alone exceeds the budget. |
| Duplicate-only or terminal receipt | No checkout or promotion. On an empty write, only replicas with zero successful applies are eligible to return. |
| Rejected or waiting settlement | Drop every successfully applied text, including cross-document wake-ups. Eligible unaffected entries can return after the request outcome commits. Replay the tree from the restored log if it had applied anything. |
| Stage 12 hold | Drop that text even when the kernel succeeded before the limit check. The held set avoids another load in that transaction. A restored trial removes its new holds. |
| Fatal write or concurrent read stop | Discard the working replicas and clear the resident cache on the write exit, next mutable entry or close. |
| Successful rebuild | Clear the cache and reload the tree from the new derived state. |

The default budget is zero. The estimate is `600 × events + 8 × inserted scalar count + 32 × parent links + 4096` bytes with a wide intermediate. An unrepresentable charge excludes the entry. B6's official `hot_growth` samples in `docs/research/2026-12-01-b6-spike2-official.json` record 587.16 bytes per added op for S1 and 283.20 for C2. The event coefficient rounds the larger trace estimate up. The scalar allowance accounts for the character-heavy short docs in those samples. B6 did not isolate parent-link and fixed costs, so 32 and 4,096 are provisional allowances. The budget bounds the estimated charges and P2d-3 owns heap calibration.

Invariant H's testkit check at `store/testkit.rs:589` validates each charge and total, cached text against a trusted cold load (visible characters, IDs and authors, undone state, controls, applied frontier and totals), and tree, held set and retained delivery accounting against disk. Scripted cases assert exact charges and recency. The reference `Ledger` and the independent settlement model remain the differential oracles. The three budgets are 0, 6,000 estimated bytes and `u64::MAX`. The one-small-document budget exercises A/B/A eviction, and scripted tests check the live continuation before reopen.

## Measurement entries

- `deliver_observed` and `settle_signed_entry_observed` buffer `AdmittedChanges` in admission order for selected documents, including wakes. The buffer is returned after commit. A hold, duplicate, rolled-back trial or commit error releases no changes from that event or trial. The branch check uses admitted branch heads and a scan of the kept pending frames for selected documents, plus checks on incoming and woken ops. Storage forwards the `VisibleChange` values without adding their offsets. The test viewer uses a per-document scalar/ID vector to preserve author and character identities, checks the end of each delete with checked addition and compares with trusted cold replay.
- `Store::metrics_reader` returns a `Send + Sync` reader with a `Weak<Database>`, the shared stop and a shared gate. A mutex covers stop/closed admission checks, upgrade and in-flight increment. The read transaction and upgraded reference are gone before decrement. Explicit close and drop mark closed under the same mutex, drain in-flight reads, take the sole strong reference and close redb once. Tests cover MVCC overlap, idle readers, close racing admission, close and drop draining a snapshot, reopen and recovery, and a reader stop surviving delivery and settlement returns.
- `Store::deliver_slice` uses `Engine::deliver_prefix` to commit one Immediate transaction. The first frame is unconditional. For later frames, the prospective bytes must fit both the caller cut and 4 MiB, elapsed writer time must be below the caller cut, and the frame count must be at most 256. B6's values are 64 KiB and 4 ms. The timer starts before processing the first frame within the transaction. Tests inject time at the boundary, exercise the byte cut and oversized first frame and count one commit. The queued writer shares the prefix selection and still drains successive transactions.

## I1 evidence by kernel

**Text — later structural failure on a hot hit.** The fixture admits an insert I and two concurrent deletes D1 and D2 of the same character. Insert L extends D1, shares D2's intent and supplies the legal cover for Undo U on parent L. The fixture replaces only D2's chain and position in `reach_R_op` with D1's coordinate. After reopen, W on U loads five rows and installs the document. A Revert of U on parents W and D2 then hits hot, loads zero rows and returns `StoreCorrupt("text judgment")`. The captured reason is `walker shift: moving primary is undone`. The replica is discarded and the next read sees `StoreStopped`.

**Tree — same-call structural guard.** The history has a low move off the initial creation and a separate branch with progressively higher creations. Only the highest creation's `reach_R_op` coordinate is changed to the low move's. Reopen succeeds. An incoming move based on the low branch names the node from the highest creation. The R lookup succeeds with the false-positive coordinate, and the checked kernel returns `StoreCorrupt("tree judgment")` with `tree move: creator Lamport order`. The next read sees `StoreStopped`. A mutation that builds a poisoned tree during a successful open and fails in a *later* resident judgment remains **unverified**. The result here establishes the same-call guard. Wrong but structurally self-consistent membership remains outside the detection promise.

Both fixtures alter only their temporary databases. The complete row keys and byte values appear below.

## Negative controls and implementation choices

The tree control changes the Revert dispatch to ordinary `apply` inside the counter window. The debug control keeps the checked insert and runs the old debug reference walk via ordinary `apply` on a disposable clone of the exact pre-judgment replica. It asserts that the extra visits come exclusively from `reaches_all`'s `oracle` counter. This exercises the real debug walk within the checked judgment without editing the kernel crate. The trial control keeps replicas a rejected trial successfully applied, and the stop control permits a returning writer to clear the flag. Each control's log includes the edited snippet, selected test, failure, exit status and restored SHA-256.

`hot.rs` owns replica bookkeeping, `stop.rs` the shared flag, and `metrics.rs` the measurement-only API. The map and ordered ticket index, the engine's temporary borrow and the returned batch are internal implementation choices. The baseline's shared rules, probe trait, reference ledger, P2b index rows, record codec, S1 schema and Op v1 remain in place. The diff is confined to authorized store and test code. No dependency, manifest or lockfile changes were needed.

The inherited `backend.rs` change is the support change beyond the direct P2d-2 paths. The testkit backend tracks the redb primary-slot baseline before a scoped observer is armed. Without it, a barrier enabled after open or on a moved writer can miss the first publication flush. This continuation reproduced that assertion failure by reinstating the old guard and confirmed the fix by rerunning the affected suites. This adds no file I/O and only affects testkit. The commit refusal and barriers in `crash.rs` and store code provide the specified fault and concurrency evidence. The existing typed table-open helper lets request and identity reads report missing tables through I5. Sharing prefix selection with the queued writer keeps the two slice rules aligned. The Group F refactor and testkit helpers serve verification.

P2d-3's calibration and P6's C30 host behavior remain in their assigned phases. Timings here are single-machine test observations under concurrent suite execution. They have no threshold. The code is in the working tree for owner review.

### Negative-control results

The first debug control attempt exposed a fixture gap. A linear append took the fast path and ran no debug oracle. The final fixture appends to an earlier sole parent while a later head exists. It establishes that ordinary apply visits the oracle in debug and that the checked judgment stays at zero.

| Control | Named test and assertion | SHA-256 before and after |
|---|---|---|
| Walking tree Revert | `a3::hot_a1_tree_revert_chain`, zero-walk gate at `a3.rs:108`, actual counts 1,001, 10,001 and 100,001 | `70422e72f15173a4f865ef57ed4b5cd1c0ea9290a59c0cfbf2d50524e19ce766` |
| Debug reference walk | `a3::hot_a1_debug_oracle_append`, zero-walk gate at `a3.rs:13`, one actual oracle visit | `70422e72f15173a4f865ef57ed4b5cd1c0ea9290a59c0cfbf2d50524e19ce766` |
| Keep successfully applied rejected-trial text | `lifecycle::hot_rejected_trial_drops_applied_and_woken_then_held_replicas`, exact residency at `lifecycle.rs:16`, document A survived with charge 5,352 | `70422e72f15173a4f865ef57ed4b5cd1c0ea9290a59c0cfbf2d50524e19ce766` |
| Clear the stop on write success | `concurrency::integrity_metrics_stop_survives_delivery_return`, stopped-result assertion at `checks.rs:19` | `7eafb69c3137911c56c7ea52b7520e646ed7583757c8a255ba669fdd2744a91e` |

All four controls exited 101 at the named assertion. The disposable source was restored byte-for-byte after each run. The two matching working-tree files were checked independently against the pre-control hashes and the restored copies.

The broad workspace and store-feature runs started before the final oracle-fixture correction. The last change affects one test only. Both dedicated P2d-2 targets were rerun against that fixture in both profiles, using the named tests and release listing shown below. No production behavior changed between the broad runs and those final target runs.

The isolated store-only build exposed an inherited import error: the stage 7 probe needed `Tab` in production, but the import was gated by testkit. The continuation made that import unconditional and kept the ordinary comparison-kernel traits behind testkit. The store-only and metrics-only checks now pass. The walking text-loader helper supplies the P2c comparison measurements under testkit.

### Broader suite totals

The workspace completed 816 passing tests and reported 11 ignored. The store-feature ledger run with ignored tests included completed 312 passing tests, and the all-feature CRDT run completed 322. The standalone P2d-0 crash target passed all 31 cases in both debug and release. The two supplemental reference runs at 6,000 estimated bytes and at `u64::MAX` each completed 123 passing tests.

## A1, H2 and H3 results

| Profile | N | Tree Revert walk steps | Kernel questions | R reads | Elapsed |
|---|---:|---:|---:|---:|---|
| Debug | 1000 | 0 | 1 | 2 | 14.852792ms |
| Debug | 10000 | 0 | 1 | 2 | 22.813167ms |
| Debug | 100000 | 0 | 1 | 2 | 259.011792ms |
| Release | 1000 | 0 | 1 | 2 | 28.634667ms |
| Release | 10000 | 0 | 1 | 2 | 14.137666ms |
| Release | 100000 | 0 | 1 | 2 | 127.17075ms |

The forked text Undo cover records 2 questions and 3 R reads. The V4 continuation records 1 question and 3 R reads. Both have zero walk steps.

| Profile | Case | Repository append (µs) | Tree append (µs) | Document append (µs) | Wake 12 (µs) | Anchor (µs) |
|---|---:|---:|---:|---:|---:|---:|
| Debug | 1000 | 38900 | 15483 | 8067 | 53133 | 47290 |
| Debug | 10000 | 28851 | 17217 | 14065 | 23324 | 32464 |
| Debug | 100000 | 8520 | 7210 | 7245 | 134903 | 8883 |
| Release | 1000 | 89583 | 42721 | 26839 | 36306 | 18326 |
| Release | 10000 | 16561 | 11687 | 34149 | 11939 | 22682 |
| Release | 100000 | 27402 | 26588 | 46740 | 22090 | 21882 |

| Profile | H3 rows | Hot append | Cold append | Trusted decode | Trusted materialization | R index time | Previous walking loader |
|---|---:|---|---|---|---|---|---|
| Debug | 1000 | 28.512958ms | 207.124083ms | 115.096783ms | 7.269666ms | 8.75µs | 180.520875ms |
| Debug | 10000 | 25.065625ms | 1.522011083s | 854.166535ms | 94.213943ms | 26.208µs | 1.1658215s |
| Debug | 100000 | 8.207166ms | 23.62461075s | 30.5412817s | 6.092636052s | 22.292µs | 36.226196625s |
| Release | 1000 | 39.317334ms | 68.814833ms | 7.470548ms | 435.53µs | 2.208µs | 6.89375ms |
| Release | 10000 | 19.790459ms | 237.168541ms | 217.912719ms | 6.752747ms | 2.667µs | 261.510334ms |
| Release | 100000 | 57.8265ms | 1.676974791s | 3.062129797s | 462.934218ms | 4.625µs | 2.706542541s |

H3 compares against ordinary apply, checks Invariant H, and continues after both a hot checkout and a cold replay. The text fixture records one trusted R question and row read per load. The cold group D suite also checks the original tree and text histories at all three sizes.

### Mutation receipts

```text
Text D2 — R row key=4751a32ce139b915e1098972e8c39b81bd9269e3dc183d978d84b4b980d4a9c0 old=010000000000000003000000000000000001000000000000000000 new=010000000000000002000000000000000101000000000000000000
Tree highest creation — R row key=63dba90b0bfdf0f796322c197c1cb25dae9cd595ed5e15b729eff12ac3648097 old=010000000000000002000000000000000201000000000000000000 new=010000000000000001000000000000000101000000000000000000
```

### Debug and release result lines

The release listing selects 15 hot and 18 integrity tests. Both profiles execute all 33 cases, including the ignored scale case, with none left ignored. The timing transcripts precede a test-only oracle fixture correction. Their H2, H3 and tree-chain cases are byte-for-byte the same as in the final runs.

| Debug result line | Release result line |
|---|---|
| `test a3::hot_a1_debug_oracle_append ... ok` | `test a3::hot_a1_debug_oracle_append ... ok` |
| `test a3::hot_a1_text_cover_and_tree_v4 ... ok` | `test a3::hot_a1_text_cover_and_tree_v4 ... ok` |
| `test a3::hot_a1_tree_revert_chain ... ok` | `test a3::hot_a1_tree_revert_chain ... ok` |
| `test a3::hot_h2_group_f_100k ... ok` | `test a3::hot_h2_group_f_100k ... ok` |
| `test a3::hot_h2_group_f_10k ... ok` | `test a3::hot_h2_group_f_10k ... ok` |
| `test a3::hot_h2_group_f_1k ... ok` | `test a3::hot_h2_group_f_1k ... ok` |
| `test a3::hot_h3_load_and_continue_at_scale ... ok` | `test a3::hot_h3_load_and_continue_at_scale ... ok` |
| `test lifecycle::hot_differential_three_budgets_and_raise_after_hold ... ok` | `test lifecycle::hot_differential_three_budgets_and_raise_after_hold ... ok` |
| `test lifecycle::hot_lru_a_b_a_and_read_does_not_promote ... ok` | `test lifecycle::hot_lru_a_b_a_and_read_does_not_promote ... ok` |
| `test lifecycle::hot_rejected_trial_drops_applied_and_woken_then_held_replicas ... ok` | `test lifecycle::hot_rejected_trial_drops_applied_and_woken_then_held_replicas ... ok` |
| `test lifecycle::hot_waiting_trial_claim_replacement_terminal_and_rebuild ... ok` | `test lifecycle::hot_waiting_trial_claim_replacement_terminal_and_rebuild ... ok` |
| `test observation::hot_observation_discards_rejected_waiting_held_and_failed_commit ... ok` | `test observation::hot_observation_discards_rejected_waiting_held_and_failed_commit ... ok` |
| `test observation::hot_observation_refuses_a_document_with_a_branch ... ok` | `test observation::hot_observation_refuses_a_document_with_a_branch ... ok` |
| `test observation::hot_observation_wake_replays_to_cold_visible_characters ... ok` | `test observation::hot_observation_wake_replays_to_cold_visible_characters ... ok` |
| `test observation::hot_slice_honors_bytes_time_and_first_frame ... ok` | `test observation::hot_slice_honors_bytes_time_and_first_frame ... ok` |
| `test checks::integrity_i3_replay_candidate_requires_an_admitted_primary_record ... ok` | `test checks::integrity_i3_replay_candidate_requires_an_admitted_primary_record ... ok` |
| `test checks::integrity_i4_audit_requires_zero_based_dag_sequences ... ok` | `test checks::integrity_i4_audit_requires_zero_based_dag_sequences ... ok` |
| `test checks::integrity_i4_missing_dependency_uses_either_index ... ok` | `test checks::integrity_i4_missing_dependency_uses_either_index ... ok` |
| `test checks::integrity_i4_open_count_lost_extra_and_compensating_rows ... ok` | `test checks::integrity_i4_open_count_lost_extra_and_compensating_rows ... ok` |
| `test checks::integrity_i5_identity_request_status_and_page_stop ... ok` | `test checks::integrity_i5_identity_request_status_and_page_stop ... ok` |
| `test checks::integrity_i5_rebuild_ordinary_commit_and_reload_errors ... ok` | `test checks::integrity_i5_rebuild_ordinary_commit_and_reload_errors ... ok` |
| `test checks::integrity_i5_recovery_accepts_only_derived_damage ... ok` | `test checks::integrity_i5_recovery_accepts_only_derived_damage ... ok` |
| `test checks::integrity_i5_store_read_stops_an_obtained_cut ... ok` | `test checks::integrity_i5_store_read_stops_an_obtained_cut ... ok` |
| `test checks::integrity_i5_write_errors_stop_and_retry_after_reopen ... ok` | `test checks::integrity_i5_write_errors_stop_and_retry_after_reopen ... ok` |
| `test concurrency::integrity_metrics_close_serializes_reader_admission ... ok` | `test concurrency::integrity_metrics_close_serializes_reader_admission ... ok` |
| `test concurrency::integrity_metrics_close_waits_for_snapshot ... ok` | `test concurrency::integrity_metrics_close_waits_for_snapshot ... ok` |
| `test concurrency::integrity_metrics_drop_drains_readers_and_releases_file ... ok` | `test concurrency::integrity_metrics_drop_drains_readers_and_releases_file ... ok` |
| `test concurrency::integrity_metrics_reader_overlaps_uncommitted_writer ... ok` | `test concurrency::integrity_metrics_reader_overlaps_uncommitted_writer ... ok` |
| `test concurrency::integrity_metrics_stop_preserves_an_in_flight_store_read ... ok` | `test concurrency::integrity_metrics_stop_preserves_an_in_flight_store_read ... ok` |
| `test concurrency::integrity_metrics_stop_survives_delivery_return ... ok` | `test concurrency::integrity_metrics_stop_survives_delivery_return ... ok` |
| `test concurrency::integrity_metrics_stop_survives_settlement_return ... ok` | `test concurrency::integrity_metrics_stop_survives_settlement_return ... ok` |
| `test judgments::integrity_i1_text_wrong_cover_reaches_later_hot_guard ... ok` | `test judgments::integrity_i1_text_wrong_cover_reaches_later_hot_guard ... ok` |
| `test judgments::integrity_i1_tree_wrong_coordinate_reaches_same_call_guard ... ok` | `test judgments::integrity_i1_tree_wrong_coordinate_reaches_same_call_guard ... ok` |

## Review fixes (`cd26576ec`)

Codex's report on the fixes was written in Chinese; this is Claude's English summary of it, checked against the diff.

1. **The differential suites at three budgets, in the `hot` target.** `tests/hot/main.rs` includes the P2a, P2e, P2b and P2c-1 suites (`cold_replay`, `reachability`, `settlement`, `store_cases`) three times through `#[path]` modules, with `REPLICA_BUDGET` 0, 20,000 and `u64::MAX` passed as a module constant (the `DEVE_TEST_REPLICA_BUDGET` variable is removed). Each budget runs 101 tests with the per-step `test_check_hot()` comparison; debug uses fewer seeds and orders (`REDUCED_CASES`), release the full counts. Codex's wall times per budget: 7 min 30 s to 9 min 24 s in debug, 20 min 47 s to 26 min 06 s in release (overlapping, under parallel test threads).
2. **The A1 negative controls in the tree.** A `testkit` switch, `Store::test_set_walking_judgment`, off by default, sends `judge` to the walking entries (`apply`, `apply_reporting`) with the counter still taken around the dispatch. `hot_a1_walking_tree_revert_chain` asserts the counter is nonzero and grows with `N`: 1,001 at 10³ and 10,001 at 10⁴, in debug and release. `hot_a1_walking_debug_oracle_append` (debug only) asserts 1 step, all from `oracle`. The positive cases stay at 0 at all three sizes; the 10⁵ cases are now `#[ignore]` and run under `--include-ignored`.
3. **Stop-table cases.** A settlement meeting a missing request page answers `StoreCorrupt("missing request page")`, then `StoreStopped`; `identity_author` answers `"field width"` and `identity_closure` `"record version"`, each then `StoreStopped`. The rebuild case now asserts, through the crash observer, that the rebuild committed before its tree reload failed.
4. **An observation refusal before judgment.** When `check_observation` refuses (a branch head or a kept pending frame outside `MAIN` for an observed document), the transaction is aborted and the call returns `ObservationBranch(doc)` without stopping the handle; the tree, holds, `hot` and stored rows are unchanged and the next delivery works (`hot_observation_precheck_refusal_keeps_the_handle_and_replicas_live`). A refusal inside the transaction, after a kernel `apply` may have run, still stops. A comment notes that `Observation::check` scans all of `pending_frames` per observed call.

Codex's acceptance on the fixed tree: 11 commands, all exit 0; workspace 821 passed and 13 ignored; `store,testkit` 319; `hot` 323 in debug and 322 in release, `integrity` 21.
