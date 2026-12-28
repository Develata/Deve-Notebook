> Historical record. For current scope and status see [work/2-p5.md](../work/2-p5.md).

> Record. Narrow re-review of P5-4's fixes (`6c0a3fa99..f0cec8193`: `65f363cb6`, Codex; `f0cec8193`, Claude, the owner's decision "移到 CommandSettlement") by a fresh Opus subagent with the codex-reviewer charter. No blocker; under the review stop rule its N1, N2, N3 and N5 were fixed in `e19fb99c6` (Claude, a same-model check, no further round); N4 resolved by the merge; the NEEDS_VERIFICATION on previews goes to P5-5. Local paths are shortened; links point to the files in the repo, whose line numbers may have moved since.

# P5-4 narrow re-review: 6c0a3fa99..f0cec8193 (65f363cb6 GPT, f0cec8193 Claude). Opus, independent adversarial, read-only

**Verdict: PASS / no blocker.** All five earlier items and the owner decision (item 6) are resolved. Neither commit introduces a defect that I could find. I found no SHOULD_FIX. Five NICE_TO_HAVE remain. Two of them, N2 and N5, are parts of the first review's repairs that were left out. One NEEDS_VERIFICATION is carried over unchanged from the first review.

## Commands run

All on the worktree at `f0cec8193`, with a clean `git status`:

- `cargo test --locked --release -p deve-ledger --features store,testkit --test command`: exit 0, 47 passed, 2 ignored (the two million-op tests). That is the 49 listed tests.
- `cargo test --locked --release -p deve-ledger --features store,testkit --test store_reference -- settlement::random`: exit 0, 1 passed. This is the `random.rs` arm f0cec8193 changed.

I ran no mutants: the repository is read-only for this review. Where I call a test discriminating, that comes from reading the code, except for C1–C14, which are the orchestrator's controls (not rerun).

## Boundaries: respected

- **Files.** All 11 changed files are under `crates/deve-ledger/`.
- **Stored and wire bytes.** The only byte-producing path that changed is the streamed detail writer, which stays byte-identical (item 5). The rest is the reach queries' return types, the `Settlement` enum and comments.
- **Tests outside `tests/command/`.** Only `tests/settlement/random.rs` changed, and only in `f0cec8193`; `65f363cb6` touches nothing outside `src/` and `tests/command/`. Net of the base `c75f22a6a`, the file gains exactly the two arms the spec sanctions.

## Item-by-item judgment

### S1: total reach queries. Resolved

- **New helper.** `Rows::is_admitted` (`disk.rs:178`) reads one record.
- **`checked_covers`** (`command_cut.rs:380-390`) answers `Ok(None)` unless `head` is admitted and `id` is either equal to `head` or admitted. Only then does it run the unchecked `Query::head_covers`.
- **`maximal`** (`command_cut.rs:392-422`) checks every member first, which is |set| record reads outside the O(k²) loop. The inner `covers` stays unchecked.
- **Internal callers keep the unchecked query.**
  - `heads` / `branch_heads` uses `Tab::Heads` IDs.
  - `CommandCut::maximal_l` uses the private `self.covers`.
  - `ReadCut::maximal_l` / `heads` now build one `Query` and reuse it.
  - `preflight` uses `is_admitted`, the same semantics as the deleted local `admitted`.
- **Real corruption stays `StoreCorrupt`.** `command_cuts_keep_missing_admitted_rows_as_corruption` deletes `reach_L_op`, `reach_R_op` or `heights` for admitted `g1`. Both cuts then answer `StoreCorrupt(<table>)` and the handle stops. `covers_x(id, id)` really reads the reach row; the test passes with the exact table name.
- **Not-admitted IDs answer `None` and the handle still works.** `command_cuts_return_none_for_non_admitted_reach_inputs` covers unknown, parked, rejected and held IDs:
  - in both argument positions, on both cuts;
  - `maximal_l` over `{c, id}`, and `maximal_l(∅) = Some(∅)`;
  - the counters: membership 16 and maxima 4, which match 4 IDs × 2 orders × 2 methods and 4 calls;
  - afterwards `reader.initialized()` and a header read succeed, and a command commits.
- **"Pending" has no separate test**, beyond parked and held. The brief only required unknown, parked and rejected.
- **Signature consistency.**
  - On both `ReadCut` and `CommandCut`: `covers_l` and `covers_r` return `Result<Option<bool>>`; `maximal_l` returns `Result<Option<Frontier>>`. Both cuts use the same `None` = "an argument not admitted" convention as `header`/`op`.
  - `heads` takes no `OpId` and stays `Result<Frontier>`, which is correct.
  - The `text_view` return shapes still differ between the two cuts: `(TextView, ViewReplayWork)` against `TextView`. That predates this fix and is deliberate, since `CommandCut` counts the work itself.

### S2: commit-info branches and branch-scoped view updates. Resolved

- **The slice.** `command_view_updates_use_commit_runs` delivers one slice `[k1 (text, B), tX (text, MAIN), tree_edit (tree, B)]`.
- **Admissions.** It asserts the exact `Admission { id, target, branch }` list, so C12 is caught.
- **View updates.** It updates a `MAIN` view pair and a `B` view pair, each loaded at `{t0}`. Each is compared with a cold `ReadCut::text_view`/`tree_view` at `cut.heads(target, branch)`.
- **Sinks.** It asserts the sink entries: `[tX]` on `MAIN` and `[k1, tX]` on B. A `MAIN` view fed `k1` diverges from cold, so C13 is caught.

### S3: previews, materialization and their counters. Resolved, with one residual (N5)

- **Counters.** `command_cut_materializations_and_previews_count_separately` asserts `(materializations, previews, scanned, fed, membership) = (2, 0, 4, 3, 4)` after the two loads. After two valid undo previews the whole `CommandReads` equals that value with `previews: 2`, so previews add no scan, feed or membership work.
- **Totals.** The cumulative `store.command_reads()` matches. The A3 counters are zero and the tables are unchanged.
- **Scope.** `command_cut_previews_refuse_wrong_scope` covers three refusals, then checks that the handle stopped and the tables are unchanged after the restart:
  - a text preview of another document;
  - a text preview of a branch the view cannot see;
  - a tree preview on another branch.
- This answers C9.

### S4: "else the first hold". Resolved, with one residual (N2)

- **Hold-only receipts.** `command_hold_without_rejection_is_reported` covers `[big]`. `command_first_of_two_holds_is_reported` covers `[big, big']`: both are held (counted at the `text_hold` barrier), and the receipt reports index 0. That catches a "last hold" mutant.
- **The beats-hold test** now asserts exactly one text hold.
- **`parking_defect`** matches the exact reason string. For the hold case it also asserts that the dependency was held.

### Item 5: small items. Resolved

- **The comment at `command.rs:639-641` is accurate.**
  - A dependency with no record is an earlier built op whose occurrence got `Response::Rejected` or `CopyRefused`, so it is in `failed`.
  - A `State::Rejected` record falls in the terminal-judgment arm.
  - A dependency still parked had an earlier occurrence (by preflight), which is either in `explained` or already returned an error.
  - So C4 is equivalent, as the orchestrator found.
- **Hot publication.** The test now commits `t0` on a store with a replica budget. It asserts `Committed` before the `command_hot/publish` barrier, that `test_hot()` was empty before and contains the document after, and `test_check_hot()`. Publication is the only way the entry can appear, so deleting it is caught.
- **Deadlock documentation** is on `Reader`, `at_cut` and `ReadCut`. It matches `close_inner`'s `wait_while(in_flight != 0)` (`reader.rs:72-73`).
- **Streamed writers.** Every former `u64(len)` site (`ids`, `overlaps`, `tree_positions`, `signing_refused`, a hunk's `missing` and `starts`, a segment's `runs`) now goes through `entries`. `entries` writes `count(len)`, then calls `take` before each item and `exhausted` after the last. Errors propagate through `?` unchanged, and the hunk and segment `return Err` cases are moved into closures without changing their meaning.
  - **Bytes are identical by construction.** `count` is `u64(count)` at the same position, and item writes keep their order.
  - **The byte-comparison tests reach every changed path with non-empty items.** I checked `vectors.json`:
    - overlaps, from X2 (3);
    - tree positions, from X4 (2) and M1;
    - signing refusals with revocations, from 4 and X6 (`ids` nested inside `entries`);
    - frontier `ids` in every base conflict;
    - `missing`, from X9, X10 and X11 (1 each);
    - `starts`, from X8 and X10 (2);
    - segment runs, from vector 3 (one intruding segment with 2 runs) and X1 (two surviving segments of 1 run each, plus one intruding segment with 1 run). I read these from the vectors' `inputs`; M1 never reaches `SegmentsWriter::segment`.
  - Both tests pass on `f0cec8193`: `command_streamed_s1_vectors_x9_and_x2`, with fingerprints, detail lengths and pages against the decoded records, and `command_streamed_m1_pages_and_hash`, against the legacy writer.
  - **The two new tests discriminate.**
    - The ±1 length lie on the second pass keeps the byte total equal, as the test's comment says, so the old length check would miss it. The test pins the reason `"streamed detail count"`, which only `take` or `exhausted` raises. The new `items` totals would also differ, but that check runs only after the second pass returns, so it never gets the chance.
    - The changed-item-total case trades 34 name bytes for a 34-byte bare node: the same tag and length, with item counts 1 and 2. Only the new `items` comparison catches it.

### Item 6: `CommandSettlement::Unrecorded(Code)`. Consistent with the amended spec

- **The old variant is gone.** `rg Unrecorded` finds no `Settlement::Unrecorded` in the branch's `crates/`, `apps/` and `docs/`, nor in `main`'s `docs/`. The variant no longer exists, so the compiler rules out any producer or matcher.
- **`Settlement` matches the amendment.** Net of the base `c75f22a6a`, it gains exactly `NotInitialized` and `InitLedgerNotEmpty`. `random.rs` nets exactly those two arms, as spec lines 211 and "Tests (P5-4)" require.
- **The variant is returned at one site only**, `command.rs:189-193`: `Ok(Judgment::Unrecorded(code))`, which comes only from `Prepared::Unrecorded` with `!code.is_recorded()`.
  - The engine is dropped and `abort(txn, savepoint)` runs before any write. The alias write happens only in `run_prepared`'s `Alias` arm, and the trial does not start.
  - The later `match` keeps `unreachable!`, which is correct.
- **A resend is judged afresh, and a test pins it.** In `command_rows_commit_refuse_retry_already_achieved_and_alias`, request 4 first gets `Unrecorded(ClockUnavailable)` with the tables unchanged. It is then resent under the same key and digest as `Refused(OutOfRange)` and recorded.
- **Rustdoc agrees with spec lines 175 and 182 on `main`.** `Settled` now says "repository check, request lookup or bootstrap rule", and the new variant says "aborted, nothing written, a resend judged afresh".

## Findings

### NICE_TO_HAVE

**N1. `Prepared::Unrecorded` accepts the store's own outcome codes.**
- **Evidence:** `command.rs:383-389` checks only `!code.is_recorded()`. `Code::NotInitialized`, `Code::RequestConflict` and `Code::InitLedgerNotEmpty` exist (`deve-model/src/code.rs:166-170`) and are unrecorded.
- **Mechanism:** a builder returning `Prepared::Unrecorded(Code::NotInitialized)` yields `CommandSettlement::Unrecorded(NotInitialized)`. The same outcome is otherwise `Settled { settlement: Settlement::NotInitialized }`.
- **Impact:**
  - One outcome gets two representations, which partly undoes the separation by producer that the owner decision sought.
  - Spec step 3 limits this outcome to "row 5, row 8a's `ClockUnavailable`" (plus whatever argument-level unrecorded codes `deve-core` may legitimately judge at the cut), and the store does not enforce that.
  - It is a builder defect only, and nothing produces it today.
- **Repair:** in `run_prepared`, treat those three codes like a recorded code (`StoreCorrupt("store outcome as command environment refusal")`), with a one-line test. Alternatively, document that `deve-core` must not return them.

**N2. The "first hold" index is pinned only at index 0.**
- **Evidence:** every command receipt with a hold code in `tests/command` has `failing.index = 0` (`transaction.rs:806`). The first review's repair also listed `[admitted op, big]`, which was not added.
- **Mechanism:** a mutant that reports a hold at index 0, such as `hold.get_or_insert((0, reason))`, would survive. I infer this from the tests; I did not run it.
- **Impact:** a wrong `failing = {index, op}` for a held op after an admitted one.
- **Repair:** run `hold_without_rejection` for `[admitted op, big]` too, expecting `Failing { index: 1, op: big.id }`.

**N3. A size-hint-inconsistent `ExactSizeIterator` panics instead of failing closed.**
- **Evidence:** `entries` calls `entries.len()`. The standard library's default `len()` panics (`assert_eq!(upper, Some(lower))`, in all profiles) when `size_hint` is inconsistent.
- **Context:** this predates the fix, since the old code also called `len()`. The store has no panic guard: `finish_write` and `write_exit` stop the handle only on `Err`.
- **Mechanism:** on the committed path the detail is emitted after the trial has already mutated `tree`, `held` and `hot`. If a caller catches the panic, the handle stays active with resident state ahead of durable state.
- **Impact:** low. It needs a defective `DetailSource` and a caller that catches the unwind.
- **Repair:**
  - Read `size_hint()` and return `bad("streamed detail count")` unless `hi == Some(lo)`.
  - Alternatively, document that the store is not unwind-safe.

**N4. The branch's spec copy lags the code.**
- **Evidence:** the worktree's `docs/work/2-p5.md:175` still lists only `Settled` and `SignerFailed`. The amendment `48e5a3909` is on `main` only, and the branch does not touch that file.
- **Impact:** none after the merge, which brings `main`'s text. Until then, `f0cec8193` disagrees with the spec on its own branch.
- **Repair:** land the branch on top of `48e5a3909` (merge or rebase) so that the code and the amended spec arrive together, as AGENTS.md's "docs in the same commit" rule intends.

**N5. No preview test returns `Ok(Err(ReplayError))`.**
- **Evidence:** `rg -n "preview_(text|tree)" crates/deve-ledger/tests` finds only the two valid undo previews (`transaction.rs:508,512`, both `Ok(())`) and the three scope refusals (`:575,581,589`). The first review's S3 repair asked for a valid preview "and an invalid one".
- **Mechanism:** refusal is the outcome the control preview exists for: an `Err(ReplayError)` mapped to a refusal in `deve-core`. Nothing checks that this outcome is counted, leaves the A3 counters and tables untouched, or leaves the handle active.
- **Impact:** the store side of the control preview's main use is unpinned. This is also the case the atomicity question below needs.
- **Repair:** in `command_cut_materializations_and_previews_count_separately`, preview an op that `apply_checked` refuses, for example an undo of an intent the view does not hold. Assert `Ok(Err(_))`, `previews` incremented with the other counters unchanged, and, if `deve-crdt` guarantees it, `text()` unchanged.

### NEEDS_VERIFICATION, carried over from the first review's V1 (not touched by these commits)

- **Previews of an op with a parent that is not admitted.** `preview_text`/`preview_tree` (`view_replica.rs:68-107`) go through `IndexedReplayPast` on the cut's rows. An op with a parent that is not admitted (for example an earlier built op of the same request) would presumably reach a `required` row read. That is `StoreCorrupt`, which stops the store: the same class as S1, left on the preview API.
- **Atomicity after `Ok(Err(ReplayError))`.** Whether the replica is left unchanged after a preview returns this is unverified (`deve-crdt`'s `apply_checked`).
- **Who owns it:** both belong to P5-5's caller contract. Either pin them there, or give previews the same `None`-style pre-check.

### Cost note (not a finding)

The public `covers_l`/`covers_r` now cost up to two extra record reads and decodes per call. If `deve-core` probes in a loop, P5-7 should include this in `CommandCut`'s measured cost.

## What I did not cover

- I did not rerun the orchestrator's controls C1–C14, run any mutant of my own, run the debug suite, run the ignored million-op tests, or run clippy, fmt or the full workspace. The orchestrator reports those, and the acceptance run on `f0cec8193` is still pending.
- I did not audit `deve-crdt` internals (`apply_checked`, `apply_admitted_reporting`) or the reach index beyond `head_covers` and `read_op`.
- I did not check the crash-barrier coverage of the new sites.
- I did not measure memory or performance.
- `apps/deve` is in scope only through the grep for the removed variant.
