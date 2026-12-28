> Historical record. For current scope and status see [work/2-p5.md](../work/2-p5.md).

> Record. Independent review of P5-4 (Codex-authored, `c75f22a6a..52729eb09`) by a fresh Opus subagent with the codex-reviewer charter. Its should-fixes S1–S4 and the small items were fixed by Codex in `65f363cb6`, checked in the [re-review](2026-12-17-p5-4-opus-rereview.md). Local paths are shortened; links point to the files in the repo, whose line numbers may have moved since.

# P5-4 review: c75f22a6a..52729eb09 (Opus, independent adversarial, read-only)

Verdict: PASS / no blocker. Four should-fixes: one is a robustness defect in the read API; three are test gaps that let mutants survive.

The review is based on code reading against `docs/work/2-p5.md`, P5-4 (lines 165–250), owner items 3, 4, 9 and 11, and S2 §1.5. The only commands run were `cargo check --locked -p deve-ledger` under four feature sets: `store`; `store,store-metrics`; `store,testkit`; `store,store-metrics,testkit`. All exited 0.

## What holds (checked against the code)

- **Steps 1–7 order** (`command.rs:118-251`)
  - Row 3a is checked before the transaction.
  - Next come the savepoint, `request_lookup`, then row 4a or 4b. A command's waiting claim answers `RequestConflict`.
  - Row 4c then reads `dag_log.first()`. None of these early answers calls `prepare`.
  - `Unrecorded` aborts without writing.
  - Every other non-commit outcome runs `restore_trial` before anything is written. Those outcomes are refused, rejected, signer failure, defect and `Err`.
  - `SignerFailed` aborts after the restore.
  - The refusal record is written on the restored rows.
  - `hot` is published only after `commit()` and only if `active()` succeeds.
- **Restore** is the shared `restore_trial` (`settlement.rs:260-293`), in `settle_signed_entry`'s order. Retained delivery bytes are left untouched on every path except a commit.
- **Judge**
  - Each occurrence keeps its own tag (`Tag`), so a copy-refused occurrence of an admitted `OpId` keeps its error (tested).
  - Delivery-time rejections are kept in build order. Held or parked occurrences that turn rejected after the fixpoint replace the recorded failure only if their index is lower.
  - Rejections are judged before holds.
- **Explained parking** (`command.rs:598-648`)
  - "Admitted under the same `OpId`" is read from the final record state.
  - A dependency that is held or recorded-rejected is a defect.
  - A parked op whose dependencies are all admitted is a defect.
  - `failed` and `explained` are processed in build order. This is well founded because `preflight` proves every dependency is admitted or built earlier. `Engine::settle` re-wakes waiters on any state change, so B5's `DependsOnHeld` and `DependsOnRejected` cannot leave a parked op behind a terminal dependency.
- **Bootstrap**
  - `is_genesis` follows P4b: root signer, empty parents, empty `auth_deps`, a Grant, and a verified signature.
  - Eligibility requires at least one frame, every frame genesis.
  - On an initialized store, any genesis frame answers `InitLedgerNotEmpty`.
  - The rule runs after row 4a/4b. A claim resend is judged again.
  - Tests cover the D51 sequence, including after restart and `rebuild_derived`, and the three race sequences.
- **Streamed writer**
  - The header layout, page capacities (1+1024·33 and 1+65,536), section order, fingerprint input and `received` placement are identical to `encode_with` and `receipt_fingerprint`.
  - The refactor of `emit_detail` is byte-equivalent: `put_time` is `u8` plus `u64` big-endian; `str` is `u32` plus bytes.
  - Vectors 4 and X6 (non-zero expiry) and X4 (position names) cover both writers against the independent fingerprints.
  - The two-pass length and tag check fails the whole transaction, which is aborted and the handle stopped.
- **Slice**: the first frame is always processed; the frame bound is `max(1)`; the byte and time bounds are checked only from the second frame on; an empty input opens no transaction.
- **Live cut**
  - The generation, `n ≥ through`, `n ≤ tip` and fingerprint checks are present (the fingerprint at `n == through` is `PREDECESSOR`).
  - Rows after `through` are always the full form (form 1), because an abbreviated row resets `through` to itself.
  - Heads come from the first later row's "before" heads, with the current heads as fallback.
- **View load**: closure first (L membership against the Frontier heads), then the branch filter, then `seq` order. `scanned`, `fed` and `membership` are counted apart, and the doc's `next_seq` cross-check is present.
- **Reader**
  - Admission happens under the gate lock after the `closed` check, so an upgrade after close is impossible.
  - `InFlight` drops its `Arc` before decrementing, so `Arc::into_inner` cannot fail.
  - Corruption sets the shared stop.
  - `Send + Sync` is asserted.
  - The reader never touches `hot`.

## SHOULD_FIX

### S1. A non-admitted `OpId` given to read queries is reported as `StoreCorrupt` and stops the whole store

- **Location**
  - `reader.rs:206-218` (`ReadCut::covers_l`, `covers_r`, `maximal_l`)
  - `command_cut.rs:238-256`, `378-388` (`CommandCut::covers_*`, `maximal_l`, `maximal`)
  - These call `reach/disk.rs:96-97` (`read_op` uses `rows.required`) and `disk.rs:163-166` (`required` turns a missing row into `StoreCorrupt(tab)`), and `command_cut.rs:385` (`rows.required(Tab::Heights, ..)`).
- **Mechanism**
  - On the reader, the `StoreCorrupt` goes through `Reader::read_txn_with` and then `stop.rs:23-26` `read_result`, which sets the shared stop.
  - On the writer, the `Err` comes out of `prepare`, then `finish_write`, and the handle is stopped.
  - By contrast, `header`, `op` and `text_view`/`tree_view` answer `None` for an unknown or pending ID.
- **Impact**
  - A client-supplied unknown, pending or rejected `OpId` reaching one of these calls before an admission check halts reads and writes with a false corruption diagnosis. Examples: a `view.inclusion` ID, a base Frontier, an anchor's Frontier.
  - The only guard is a doc comment ("IDs must be admitted"), so correctness depends on every P5-5/P6 caller. The failure is disproportionate: a latched, store-wide stop.
- **Smallest repair**
  - In the public `ReadCut` and `CommandCut` wrappers, check that each input ID is admitted (one `record` read each) and return a non-corruption answer. For example `Result<Option<bool>>` and `Result<Option<Frontier>>`, or a dedicated `NotAdmitted` error that does not stop the store.
  - Add a test: `covers_l` with an unknown ID leaves `store.initialized()` `Ok`.

### S2. Commit-info branches and branch-scoped view updates are untested (mutants C12 and C13 survive; they are test gaps, not equivalent mutants)

- **Location**
  - `commits.rs:318-326` (`Admission.branch`)
  - `view_replica.rs:182-184` (`branch_visible` filter in `Reader::update`)
  - Tests: `reader.rs:366-419` (`command_view_updates_use_commit_runs`) uses only `MAIN` ops. No test reads `Admission.branch`.
- **Mechanism**
  - C12 records `MAIN` for every admission. It is observable: `update` compares `record.header.branch != entry.branch` and fails, and P5-5's event routing reads the field. But no test has a non-`MAIN` admission.
  - C13 applies a branch-B op to a `MAIN` view. That breaks condition V, yet it passes because the commit holds only `tX` on `MAIN`.
- **Impact**: P5-5's view cache and event routing rest on exactly these two facts, and nothing pins them.
- **Smallest repair**: one test that commits a branch-B text op and a `MAIN` op in one slice or command, then:
  - asserts each `Admission.branch`;
  - updates a `MAIN` view and a B view from that `CommitInfo`;
  - compares each with a cold `text_view`/`tree_view` at the new heads.

### S3. Previews and command-cut materialization are untested, and so are their counters (mutant C9 survives; test gap)

- **Location**
  - `command_cut.rs:165-223` (`text_view`, `tree_view`, `preview_text`, `preview_tree`)
  - `view_replica.rs:68-107` (the scope assertions)
  - `transaction.rs:274-324` asserts no counter for materializations, previews, `scanned` or `fed`.
  - `rg preview_ crates/deve-ledger/tests` finds nothing.
- **Mechanism**: no caller in any test, so the scope check, the counting and the "previews do not touch A3 counters or tables" property are unexercised.
- **Impact**: the spec requires each query to be counted, previews and materialization included (P5-4 "CommandCut's queries"). C9 shows the scope guard can be deleted unnoticed. The guard is reachable from the public API with a wrong-document or wrong-branch op.
- **Smallest repair**: extend `command_cut_reads_are_counted_apart_from_judgment` to:
  - materialize a text view and a tree view, then preview a valid control op and an invalid one;
  - assert `materializations`, `previews`, `scanned`, `fed`, `membership`, with A3 counters still zero and tables unchanged;
  - assert that a mismatched-scope preview gives `StoreCorrupt("text preview scope")` and `("tree preview scope")`. Run this on a throwaway store, since it stops the handle.

### S4. The judge's "else the first hold" branch has no test, and the hold-dependent tests do not assert the hold

- **Location**
  - `command.rs:556-557`, `569-574`
  - `transaction.rs:473-505` (`command_later_direct_rejection_beats_hold_and_restores`)
  - `transaction.rs:417-471` (`parking_defect("hold")`)
- **Mechanism**
  - No command receipt in `tests/command` carries a hold code: `rg CapacityExceeded|DependsOnHeld` finds only `codes.rs` and the signer test's post-retry state.
  - The "later rejection beats hold" test never checks that `big` is held. It would pass identically if `big` were admitted.
  - `parking_defect` matches `Err(StoreCorrupt(_))`. For the "hold" case, a non-held `big` would still fail, through "command parked with admitted dependencies", so the test can pass for the wrong reason.
- **Impact**: owner item 3 (a)'s fallback (first hold when there is no rejection) and P2e's hold-versus-rejection order are unpinned for commands. The hold-defect case is only nominally covered.
- **Smallest repair**
  - Add `[big]` and `[admitted op, big]` commands, each expecting a rejected receipt `CapacityExceeded` with `failing = {index of big, big.id}`.
  - In the beats-hold test, check `big`'s delivery response on a control store.
  - In `parking_defect`, assert the exact reason per case: `"command parked with admitted dependencies"` for alone, unrelated and copy; `"command parked behind terminal judgment"` for hold.

## NICE_TO_HAVE

- **N1. C4 is an equivalent mutant.** `command.rs:632-636`: a `Parked | None` dependency outside `failed ∪ explained` is unreachable.
  - Why it is unreachable:
    - `preflight` makes every non-admitted dependency an earlier built op.
    - A built op with no record had a `Rejected` or `CopyRefused` response, so it is in `failed`.
    - A built op that is still parked has an earlier `Parked` occurrence. That occurrence is either already in `explained` or failed the check first.
    - Forced parking only injects ops whose dependencies are admitted.
  - Keep the check as a defensive check, add a comment stating this invariant (or turn it into a `debug_assert`), and see S4's reason-string assertions.
- **N2. Streamed emitters trust `ExactSizeIterator::len()`.**
  - Affected: `streamed.rs` `ids`, `overlaps`, `tree_positions`, `signing_refused`, `segment` runs, `hunk` `missing` and `starts`.
  - The count is written from `len()`, then the items are iterated without counting them. A lying iterator writes a self-consistent but undecodable record, because the two-pass check compares only the total length. The callback writers do check their counts.
  - Repair: count the emitted items and compare them with the declared length.
- **N3. Detached replicas are dropped on signer failure.** `command.rs:212-216` drops the detached, unapplied replicas instead of publishing them back as the rejected path does. The spec allows this; the cost is cold reloads only.
- **N4. `Settlement::Unrecorded(Code)` (interpretation point 1) widens the shared public enum.**
  - Only `settle_command` returns it, so every entry-side exhaustive match gains a dead arm.
  - `CommandSettlement::Unrecorded(Code)` would keep `Settlement` to what the spec lists.
  - Either way, the owner should acknowledge it as a third new variant beyond the spec's two.
- **N5. Empty product signed entry (interpretation point 6).**
  - `settle_entry_with_commit` looks the record up before checking emptiness. So an empty entry can get `RequestConflict`, or `NotInitialized` on a fresh store. `settle_with` answers `EmptySignedEntry` before any transaction.
  - In S2, empty input is a row-1 argument error, not a state-dependent one.
  - Repair: move the `is_empty()` check before the transaction, as `settle_with` does. Interpretation point 6's answer is literally consistent with "≥1 frame" but makes an argument error depend on state.
- **N6. `live_cut`/`live_tip` for non-view groups.**
  - For a `Repository` group, both silently return the current, always-empty heads: delivery rows and `Tab::Heads` record only `has_view` targets.
  - Repair: refuse or `debug_assert` that groups are `Doc` or `Tree`.
- **N7. Post-commit `self.active()?` can lose a committed answer.**
  - Locations: `command.rs:245`, `settlement.rs` `settle_entry_with_commit`, `mod.rs` `deliver_product_slice`.
  - If a reader stops the handle between the commit and this check, a durable commit returns `Err`. A resend then returns the receipt. `settle_signed_entry` uses `if active().is_ok()` instead.
  - `retained_delivery_bytes` is also set before the active check; the spec says "only while active". This is harmless because a stopped handle is dead.
  - Document the behaviour or align the three entries.
- **N8. Memory.**
  - `preflight` builds a temporary `HashSet` of every built `OpId`, roughly 40 MB or more at 10⁶ ops. It sits on top of the occurrences (34 B each) and `CommitInfo` (about 65 B each).
  - A sorted `Vec` or the occurrences themselves could serve the "earlier built" check.
  - P5-7 should record the peak with all three alive.
- **N9. Bisectability.** `52729eb09` alone does not compile the lib unit tests: the `store/tests.rs` constructor is fixed only in `6c0a3fa99`. Land both commits together or squash them.
- **N10. Same-thread deadlock hazard.**
  - Closing or dropping `Store` inside a `Reader` closure on the same thread blocks forever: `at_cut`, or `update`'s `ChangeSink`. `close_inner` waits for `in_flight == 0`.
  - Document it on `at_cut` and `update_*`.
- **N11. The hot-publication test is negative-only.** `command_publishes_hot_only_after_successful_commit` never asserts that the `command_hot` barrier fires, after the commit, on a successful command.

## NEEDS_VERIFICATION

- **V1. Preview atomicity and preview dependencies.**
  - After `preview_*` returns `Ok(Err(ReplayError))`, is the view replica unchanged? That is the atomicity of `apply_checked` in `deve-crdt`, which was not checked here.
  - A preview of an op whose parents include a not-yet-admitted built op reaches `replay_member`'s missing row. That is `StoreCorrupt`, which stops the handle: the same class as S1.
  - Both are P5-5 caller contracts worth pinning.
- **V2. `Limits::uniform(6)` with six characters.** It is unverified that this yields `Held(CapacityExceeded)` in the two S4 tests. That is inferred by analogy with `uniform(8)` and eight characters, which the signer test asserts.

## Interpretation points 1–9

| # | Verdict |
|---|---|
| 1 | Acceptable; see N4. |
| 2 | Acceptable. |
| 3 | Acceptable: the legacy byte bound is preserved by `byte_cut.min(BATCH_BYTES)`. |
| 4 | Sound: the higher-ranked closure keeps the snapshot from escaping. |
| 5 | Sound: the lifetime `'a` cannot borrow the cut. |
| 6 | See N5. |
| 7 | Reasonable: `check_inserts(1025)` keeps the shadow oracle. |
| 8 | Fine. |
| 9 | Fine: the P2d barrier names are kept. |

## Mutation survivors

| Mutant | Assessment |
|---|---|
| C4 | Equivalent (N1) |
| C9 | Test gap (S3) |
| C12 | Test gap (S2) |
| C13 | Test gap (S2) |

## Not covered

- I did not run the `command` suite, the ignored million-op tests, the workspace gates or any mutation rerun. I relied on the orchestrator's evidence for those.
- `deve-crdt` internals: `apply_checked`, `apply_admitted_reporting`, `order_in_slot`.
- Reach-index internals beyond `read_op` and `head_covers`.
- `crash` barrier coverage of the new sites.
- Memory peaks, which are P5-7's.
- `apps/deve`, which is P5-5/P5-6's.
