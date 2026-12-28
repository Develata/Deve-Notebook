> Historical record. For current scope and status see [work/2-p5.md](../work/2-p5.md).

> Record. Independent review of P5-3 (Codex-authored, `08c3557d9..6bae8aff7`) by a fresh Opus subagent with the codex-reviewer charter. Local paths are shortened; links point to the files in the repo, whose line numbers may have moved since.

# P5-3 review (Opus, independent, adversarial): `08c3557d9..6bae8aff7`, branch `p5-3-reporting-entry`

**Verdict: PASS / no blocker.** There are 2 SHOULD_FIX, 1 NEEDS_VERIFICATION and 7 NICE_TO_HAVE findings.

I ran experiments in a copy of the tree: `<scratchpad>/p5/review-p5-3-20261216081510/wt`, with a separate target directory `.../target`. The original worktree is untouched: `git status` is clean and HEAD is `6bae8aff7`.

## What I checked, and how

- **Diff.** I read the full source and test diff against the signed P5-3 text: `docs/work/2-p5.md:147-163`, the Boundaries at `:401-412`, and the parts table. I also read the existing `apply_reporting`, `apply_reporting_checked`, `check_edits`, `report`, `rebuild`, `apply_control` and `apply_event`, the `Doc` edit log (`doc.rs`), and `Seq` cursors.
- **Boundary.** The diff is purely additive outside new files: two `mod` lines, a new `ChangeSink` trait, and the new `Walker::order_in_slot`. Nothing changes `apply`, `apply_checked`, `apply_reporting`, `ReplayError`, `ReplayPast` or `LogCorrupt`. The lockfile gains only the `serde_json` dev-dependency line.
- **Original tree suite.** `cargo test --locked -p deve-crdt --all-features` exits 0, all binaries ok. I ran it against my scratch target dir.
- **Coverage of the hidden-order query across replica states.** I instrumented the scratch copy to count which walker branch serves each `order_in_slot` call. Across the committed `order_in_slot_reference_*` tests, the counts were:
  - kept base-0 walker: 39,668
  - retained base-0 walker: 400
  - later-base walker (rebuild): 1,248
  - no walker (rebuild): 2,296

  All four branches the spec cares about are exercised.
- **Stress on the contract** "listed order = `ReferenceText` order restricted to the slot":
  - Setup: seeds 100–900 × steps {12, 40} × 3 random delivery orders.
  - Five replicas: optimized `apply`, optimized `apply_admitted`, `without_optimizations()` (always a base-0 walker; the committed test does not include it), and `with_node_capacity(true|false, 3)` admitted.
  - Before each real event, two refused events (out of range) are fed to the `apply` replicas.
  - Every slot between consecutive visible characters and every two-wide slot was checked, with the `None` bounds.
  - Result: all pass. Branch counts: 7,963,906 / 61,290 / 49,554 / 253,740.
- **Stress on the reporting differential:**
  - Setup: seeds 100–1500 × steps {4, 6, 8, 10, 48} × admitted replicas `new()`, `without_optimizations()` and `with_node_capacity(true, 3)`.
  - Each event is compared against `apply_reporting` on a checked replica.
  - Visible-run walk, frontier, `undone` and `control` are all checked.
  - Result: all pass, 177,820 runs reported.
- **Mutants against the committed tests:**

  | Mutant | Result |
  |---|---|
  | `coalesce_deletes` with no cascade | killed |
  | `coalesce_deletes` merging forward only | killed |
  | `coalesce_deletes` removed | killed |
  | insert offset forced to 0 | killed |
  | one callback per character | **survives every test except `admitted_reporting_million_character_undo_is_one_run`** (SHOULD_FIX 1) |

- **`coalesce_deletes` against `report`:**
  - It is step-for-step the same merge.
  - Inserts end a delete group in both.
  - The in-place stack is sound: `written ≤ read` always holds, so nothing unread is overwritten.
  - Every `u32` sum it forms is exactly one that `check_edits` verified. `pos + len` is only evaluated when `p != pos`, thanks to the `&&` short-circuit, which matches the check.
- **"On `Err` the sink has received nothing":** holds. Every early return precedes the first callback. After `check_edits` passes, the loop calls only `store.rec` (validated by `try_rec`), `store.id` and the sink.
  - Damaged-log case: covered by the unit test, whose first edit is valid and second invalid.
  - Partial-edit-then-error case: covered by `admitted_reporting_damaged_event_with_partial_edit_is_silent`.
  - Detectable wrong-membership case: covered.
  - The "edit log already on" branch I checked in scratch: a panicking `ReplayPast` leaves the log on, and the next call answers `LogCorrupt("text reporting: edit log already on")` with an empty sink.
- **`text_of` bounds:**
  - `offset + len` is computed with `checked_add`.
  - `end ≤ r.len` bounds the store range.
  - `Chunked::slices(s, s)` is empty and does not panic at a chunk boundary or at the store's end.
  - A non-insert or unknown op answers `None`.
- **`visible_runs`:** runs are maximal per `(op, consecutive offsets)`. Doc invariant D2 forbids two adjacent spans continuing each other, and the walk splits only at source-insert boundaries.
- **`Walker::order_in_slot` termination:**
  - `lookup` returns an item cursor with `idx < len`.
  - `first` and `next` go through `normalize`, so item cursors are canonical.
  - The comparison `bound == c` is therefore sound.
- **Million-character fixture (debug and release):** one insert run `(0, op1, 0, 10⁶)`, zero deletes, all `ReplayCounters` at 0. The live-heap increase over the call is **1,080 B** (baseline about 4.03 MB).
- **`slot_tests`:** they run under plain `cargo test -p deve-crdt`, because the self dev-dependency turns on `testkit`. `include_str!` resolves to the P5-0 vectors. The test compares the replica's full order with the generator's `full_order` (C-visibility included) and 5 query slots. The hand-written event histories differ from the generator's, for example I6-4. That is acceptable: the test asserts the resulting `C` text and the generator's full order, and the query depends on nothing else.

## Findings

### SHOULD_FIX 1: the fragmentation test does not pin the run form

- **Location:** `crates/deve-crdt/tests/admitted_reporting.rs`, `admitted_reporting_fragmented_restore_and_spans_crossing_source_inserts`.
- **Mechanism:**
  - The test asserts `maximal_runs(&expanded_edits(&admitted, &runs.0)) == maximal_runs(&expected)`.
  - `compare_event` has already asserted `expanded_edits(&admitted, &sink.0) == expected` one line earlier, so this assertion is implied.
  - The pinned literal is `maximal_runs(&expected)`, which describes `apply_reporting`'s output, not the sink's.
  - Nothing inspects the raw `runs.0`.
  - Evidence: the "one callback per character" mutant passes this test and every other test in `admitted_reporting.rs`. Only the 10⁶ peak test kills it.
- **Impact:**
  - The spec's run-count check on the fragmented fixture is satisfied only in letter. Normalizing both sides erases the count.
  - A regression that over-fragments, without fully expanding a 10⁶ run, would go unnoticed. One example is splitting a restore per walker record of a fragmented history.
- **Smallest repair:** in that test, also assert that the raw sink runs equal the three maximal runs, `assert_eq!(runs.0, [Insert(0, op1, 0, 1), Insert(2, op1, 1, 1), Insert(3, op2, 0, 2)])`. If the owner wants the property in general, also assert a run-level bound in `compare_event`: the raw run count, after merging continuing same-op runs, equals `maximal_runs(expected).len()`.

### SHOULD_FIX 2: `order_in_slot` rebuilds the whole history on every call when no base-0 walker is kept, and discards it

- **Location:** `crates/deve-crdt/src/text/egwalker/slots.rs`, the `rebuild(0)` arm.
- **Mechanism:**
  - Most replicas have no base-0 walker: a replica cleared at a single head (every committed `C` trial state after the command's ops) or a walker with a later base.
  - In those replicas each call replays every event from the empty prefix, then drops the walker. `&self` prevents caching, and installing the walker would change `apply`'s walks, which the boundary forbids.
  - Measured per call, with an empty slot, in release, on a linear history of single-character inserts with no walker kept:

    | Ops | Time per call |
    |---|---|
    | 10³ | 95 µs |
    | 10⁴ | 1.56 ms |
    | 10⁵ | 17.4 ms |

  - P5-6 deduplicates slots per command but must still call once per distinct slot. A refusal or `--merge` commit with `k` slots therefore costs `k` full rebuilds, `Θ(k · history)` time, with a full walker's peak each time.
- **Impact:**
  - The spec's cost clause ("bounded … by what the kernel must rebuild") is met literally per call, but the same rebuild is not *necessary* for the second slot.
  - P5-7's `hidden_order` scenario ("per refusal or `--merge` commit") will charge `k×`.
  - Fixing the API now is cheaper than after P5-6 binds to it.
- **Smallest repair:** keep `order_in_slot` as specified, and add a batch form that rebuilds at most once:
  - either `order_in_slots(&self, slots: impl IntoIterator<Item = (Option<CharId>, Option<CharId>)>, f: impl FnMut(usize, &[(CharId, bool)]))`,
  - or a borrowed handle `full_order(&self) -> FullOrder<'_>` that owns the temporary walker and answers repeated queries.

  Neither touches the replica's state. The testkit counter can count slots. Alternatively, the owner may accept the per-call cost and leave it to P5-7. If so, record the choice.

### NEEDS_VERIFICATION: panic surface of the new public API on a replica the trusted replay accepted

- **Location:**
  - `slots.rs`: `expect("slot anchor must exist")`, the `assert!` on kind and offset, and `rebuild(0).expect(..)`.
  - `walker.rs` `order_in_slot`: `expect("slot anchor must have a record")`, `assert!(visible)`, and the two ordering `assert!`s.
  - `reporting.rs` `visible_runs`: `expect("visible span is backed by an insert")`.
- **Mechanism:**
  - The sibling trusted entries answer `LogCorrupt` and "never panic". `order_in_slot` and `visible_runs` panic instead.
  - Some panics come from caller misuse: an unknown, hidden or misordered anchor. Others come from replica inconsistency: `rebuild(0)` failing, or an anchor visible in the doc but hidden in the rebuilt walker.
  - On misordered anchors in different records, the walk extends `out` to the end of the sequence before asserting.
  - My two attempts to reach the inconsistency arm via a wrong `ReplayPast` answer both ended at `apply_admitted` as `LogCorrupt` (`kept insert: locate past end`, `rebuilt insert: locate past end`), with no question asked.
  - Undo-cover answers feed `e_count`, which `rebuild(0)` also uses, so I believe the doc and the rebuilt walker stay consistent. Under that belief only real corruption reaches these panics. I did not prove it.
- **Impact:** if reachable, a corrupted or wrongly indexed store would panic the engine's writer thread during a command, where `StoreCorrupt` is meant to stop the handle.
- **Repair (owner's call):**
  - Minimum: a `# Panics` section on both methods.
  - Better: `order_in_slot` returns `Result<(), LogCorrupt>` (or `Step`) for `rebuild` and lookup failures and for walker-side anchor-state mismatches, keeping panics for evident caller misuse.

  The spec fixes no return type, so this is an addition, not a contract change.

### NICE_TO_HAVE

1. **A third source of non-maximal insert runs.** Across the stress run, 663 of 177,820 reported runs continue the previous insert: same op, consecutive offset, contiguous position. One example is a `Revert` reporting `Insert(10, op1e, 0, 1)` and then `Insert(11, op1e, 1, 1)`, where `apply_reporting` reports `Insert(10, 2 chars)`. The walker restores per record. This breaches no contract: the doc comment says an `apply_reporting` insert may be several runs, and the spec does not require maximality. But it is a cause beyond the two the spec names ("one kernel span may cross source inserts and a concurrent insert splits a restore"). **Repair:** merge continuing same-op inserts in the `coalesce_deletes` pass, O(1) each, since a continued insert keeps its `pos`. Or state the non-maximality in the `ChangeSink` docs so P5-5's rope check never compares raw runs.
2. **The new entry's "edit log already on" branch has no committed test.** It is only covered for `apply_reporting_checked` (`tests/apply_checked.rs:1275`). It behaves correctly in my scratch test. **Repair:** add a five-line test (a panicking `ReplayPast`, then the call).
3. **The 10⁶ fixture's peak is printed with `eprintln!` only.** It is visible only with `--nocapture` and is not asserted. The spec says "recorded". **Repair:** put the 1,080 B figure in P5-3's implementation record, and optionally assert a loose bound such as `< 64 KiB` so it gates.
4. **The P5-3 acceptance command does not select the hidden-order tests.** `cargo test … admitted_reporting` does not match the `order_in_slot_*` tests; the integrator ran them separately. Also, `slot_tests` is `cfg(all(test, feature = "testkit"))`, so it would disappear silently if the self dev-dependency's feature changed. **Repair:** list the `order_in_slot_*` names in the implementation record, per P5's "Selection is checked by name", and add the filter to the part's verification.
5. **Thread-local call counter.** It counts calls on the current thread only, which is documented. If P5-6's engine ever runs commands off the test thread, every "zero calls" assertion passes vacuously. **Repair, for P5-6:** pair each zero assertion with a positive control through the same harness and thread.
6. **No docs updated in the commit.**
   - `egwalker.rs`'s module docs do not mention the new entry, walk or query.
   - `doc.rs:35-36` still says the log is off "always, outside `apply_reporting`". That was already stale for `apply_reporting_checked`.
   - P5-3's implementation record is pending.
7. **`visible_runs` does one `event_of_char` lookup per run,** O(R log E), and bumps the `char_lookups` probe. `push_chars` instead steps sequentially to the next insert (`e += 1` past non-inserts). Minor cost.

## What I did not cover

- I did not cross-read S1 §3, S1 §9 and `2-p2c.md` beyond what the P5-3 text quotes.
- I ran no independent mutants of `order_in_slot` itself. I relied on the integrator's controls (omitting hidden records, all visible, later base without rebuild) plus my own coverage and stress runs.
- I did not re-run wasm32, clippy, fmt or the ledger suites.
- I did not prove that an undetected wrong membership answer cannot make `rebuild(0)` fail (the NEEDS_VERIFICATION above).
- I did not measure a large-slot or high-concurrency `order_in_slot` peak; that is P5-7's.
- I used no web sources; none were relevant.
