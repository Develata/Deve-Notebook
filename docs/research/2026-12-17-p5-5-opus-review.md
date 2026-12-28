> Historical record. For current scope and status see [work/2-p5.md](../work/2-p5.md).

> Record. Review of P5-5 (`a8ac24568..c0f255153`: `deve-core`, with the `deve-ledger` and `deve-model` additions under the owner's boundary widening) by a fresh Opus subagent with the codex-reviewer charter, on Codex-authored code. PASS, no blocker. Its SHOULD_FIX 1–4, 6 and 7 and N1, N5 and N8 were fixed by Codex in `b1e0accd2`; SHOULD_FIX 5 (whole-tree clones) became D67, after the merge; SHOULD_FIX 6 (the rope's run list) and N2 (unbounded channels) are recorded inputs to P5-7 and P6. K10 and K10b are equivalent mutants. Local paths are shortened; line numbers may have moved since.

**Verdict: PASS / no blocker.** I found no correctness defect against the spec. There is one merge-gating SHOULD_FIX: by the owner's standing criterion, several user-visible behaviours have no test (item 1). The remaining SHOULD_FIX items are hot-path cost or memory against the owner's criteria.

I worked on `c0f255153` in read-only mode and changed no file. I reran `cargo test --locked --release -p deve-core --features testkit -- --include-ignored`: 24 passed. I also ran `cargo test --release -p deve-core -- --list` without `testkit`: 0 tests (see N6).

## The four surviving controls

- **K10 and K10b: equivalent mutants, no finding.**
  - `entry.heads` is always the exact description of the entry's content:
    - it is set from `cut.heads` at load in `read`;
    - it is set from `after[key]` after an update;
    - it is left unchanged only for keys the commit did not touch, and those keys really are unchanged.
  - Content is a function of the R heads (the view theorem), so the heads check alone is sound.
  - `position == tip` alone is also sound:
    - every insert stamps `self.tip`;
    - every gap, generation change or rebuild clears the cache;
    - `miss()` advances `tip` without advancing `applied`.
  - No reachable state has `position == tip` with stale heads, or equal heads with stale content. So no test can kill either mutant alone.
  - Keep both, as the spec requires (cache.rs:236), and record K10 and K10b as equivalent in the controls.
- **K12b: a real behaviour difference that no test observes.**
  - Without `charge <= budget`, an entry larger than the budget is inserted.
  - `trim` (cache.rs:204–209) then evicts every older entry in LRU order, and finally the new entry itself.
  - So one oversized read empties the whole view cache. With the filter, older entries survive.
  - Condition V still holds, so it is a cache-retention and performance difference, visible through `take_view_work` and `test_cache_state`.
  - K12 (both filters removed) behaves like the original at budget 0, because every charge is at least 4644 bytes, and like K12b otherwise.
  - The missing test is in item 1.

## SHOULD_FIX

1. **User-visible behaviours with no test** (owner criterion). A grep of `tests/views/*.rs` shows none of these is exercised:
   - `tree.list` with more than one page: the `(name bytes, NodeId)` cursor and tie order (read.rs:381–417);
   - the tree export of `view.get`/`view.checkout` across pages (the `SnapshotPosition::Node` cursor, read.rs:502–516);
   - `PageCursorInvalid` and `FrontierUnknown`;
   - `InvalidPath`, `PathNotFound`, `PathNotADirectory`, and a `TRASH` root in `tree.resolve`;
   - `view.inclusion` at `Tip`. This is the whole `branch_tip(all=true)` path (version.rs:187–199). The owner item 12(a) cases "rebuild between two calls" and "early concurrent op" are also missing;
   - `identity.grants` across pages, at `Tip`, with the governance heads carried on every page;
   - `history.list`: the intent filter, `Revert` targets split across pages, and `Undo`/`Delete` rows;
   - the "appends during a read" bullet. The current test holds one `ReadCut` across an append; it never pages to the end at `Tip` after the append;
   - the rope page path at `start > 0`. Every multi-page document test runs at budget 0, so `Viewer::page` is untested for partial runs (rope.rs:111–134);
   - K12b.

   Repair: add one `views_*` test per bullet.

2. **Paging cost at a version older than the tip** (decision 2).
   - `read` replays every non-current read cold (cache.rs:229–232), and every page repeats it.
   - A tip read becomes non-current for its remaining pages as soon as the same document, or any tree op, commits (the cursor's version is then older than the tip).
   - Paging a large document while agents edit it, which is the product premise, is therefore O(pages × target log × |F|).
   - Repair: keep the last cold replica keyed by `(target, branch, exact version)` in the same LRU and budget. Its proof is the immutable version, which stays within "use an entry only when the proof matches".

3. **Per-commit work grows with the cache size.**
   - `update` collects every resident key (cache.rs:297–304), then does `remove` + `insert` for each one, including untouched entries (cache.rs:365–404). That is BTreeMap and BTreeSet churn plus a charge recomputation for each.
   - A budget of a few hundred MiB holds tens of thousands of entries at 4.6 KiB or more each. That means milliseconds per commit, against S1's 4 ms slice bound.
   - Repair: touch only touched ∪ missing keys. Stamp untouched entries in place, or use one cache-wide applied position: a gap clears everything anyway, so per-entry stamping adds nothing.

4. **Whole-closure walk per read.**
   - `visit_closure` (version.rs:122–137) decodes every op in `closure(F)` across all DAGs, payloads included, through `cut.op`.
   - It also builds a `BTreeSet` of the closure plus member and parent sets.
   - It runs on the first page of every historical branch read, on every `project_base`, and on `view.inclusion` at a Frontier.
   - With 10⁶ ops that is roughly 50+ MB transient per call (an estimate, not measured), against the 768 MB target.
   - Repair: compute each target's R heads from that target's history index with `contains`, as the ledger's `load` already does, without decoding payloads.

5. **Whole-tree clones.**
   - `Views::tree` returns `view.nodes()`, which is `MoveTree::tree.clone()`. Every `tree.list` page, every tree export page and every `tree.resolve` clones the full map (cache.rs:271–283).
   - Each tree-touching commit clones it twice more for every tree entry, the resident `MAIN` tree included (cache.rs:389–394).
   - Within the signed boundary this cannot be fixed: `TreeView` only exposes an owned `nodes()`.
   - Repair: the owner either grants a borrowed iterator, or a changed-node sink in a later part, or records this as a known P5-7 cost item.

6. **The rope's run list is linear.**
   - `Viewer::split` scans the runs and uses `Vec::insert`/`drain` for every edit (rope.rs:65–95), so one commit costs O(edits × runs).
   - It is bounded only because a commit with more than about 32k admissions exceeds the 1 MiB `row_bytes` and is reset instead.
   - `page` is O(runs) per page.
   - Repair: give the runs a position index (B-tree or prefix sums), or measure it in P5-7.

7. **`identity.grants` recomputes the governance heads on every page** (read.rs:649). Each page rescans the whole Repository history, although `F` is fixed. Repair: compute them on the first page only, or carry them in the cursor.

## NICE_TO_HAVE

- **N1:** `update` calls `live_cut(previous)` even when no key is missing (cache.rs:332). A commit over `row_bytes`, about 32k admissions, is written abbreviated and sets `through = n`, so `live_cut(n-1)` reports `Evicted`. The whole cache is cleared, the `MAIN` tree included, and subscribers get `reset`, although every entry could have been updated directly. Skip the call when `missing` is empty.
- **N2:** subscriptions use unbounded `mpsc` channels (events.rs:133–145). A subscriber that never reads grows without bound, `TextChange` text included.
- **N3:** `Reader::stop_after_commit_error` is public on every `Reader` clone, including those P6 will hand to other threads. `Engine` owns the `Store`, so a `Store` method would suffice. The owner allowed this API, so this is only a note.
- **N4:** `Engine::new` trusts the directory the caller passes, so `RepoStatus.directory` can name the wrong path.
- **N5:** for a subscribed entry that is too large for the budget, `set_interest(true)` builds a rope every commit before the insert filter rejects the entry.
- **N6:** `tests/views/main.rs` is `#![cfg(feature = "testkit")]`, so the AGENTS.md workspace gate runs 0 `deve-core` tests. Only the explicit P5-5 acceptance commands run them.
- **N7:** the `deve-core` tests include `deve-ledger`'s `tests/common` and `tests/support` by `#[path]`, which couples the two test suites.
- **N8:** `read` treats an unknown `DocId` as current (empty heads) and caches an empty entry of at least 4644 bytes. A caller can churn the LRU this way, though only within the budget.

## NEEDS_VERIFICATION

- **V1:** `TreeView::charge` counts no name bytes (`add_event(…, 0, …)`). Non-`MAIN` trees may be undercharged; calibrate in P5-7.
- **V2:** `contains` costs |F| `covers_l` calls per op. For `anchor.list` at an `A_tip` as wide as V2 (32,763 heads), each non-head Repository op does about 32k probes per page. Measure it.
- **V3:** `LiveCutInvalid::PrefixMismatch` at the engine's own previous position is handled as a gap and reset, not as corruption. Confirm that is intended.

## Spec conformance checked with no finding

- Closure is taken first, then the branch filter: in `load`, in `replay_heads`, and in history.
- `UnknownBase`, `UnknownAnchor`, and `AnchorBranchMismatch` (branch reads only).
- Governance heads never appear in a branch version.
- `A_tip` is reading (a).
- Every page carries the first page's version.
- `view.inclusion` judges against `R`, with admission at the call's own cut.
- `next_base` returns `maximal_l(B ∪ ops)`: `B` for zero ops and for `anchor.create`, `None` for aliases.
- `project_base` restricts after the closure, never by filtering the Frontier.
- The four post-commit outcomes are kept apart, and no event is published on any error.
- The error class is kept, the store stops, and a resend after reopen returns the receipt.
- The resident `MAIN` tree is outside the budget; budget 0 keeps nothing else.
- `rebuild_derived` clears every entry.
- No `StoreCorrupt` (which stops the store) can be produced from caller input.
- No reader closure closes the store.
- `alias_fingerprint` matches the item 12(b) form.
- No direct `deve-crdt` edge.

## Not covered

- I did not rerun the workspace, `deve-ledger` or crash suites, nor the implementer's 19 controls. I did not mutation-test my own claims.
- Nothing was measured; every cost above is inferred from the code.
- I did not audit P5-4's ledger primitives (`live_heads`, `position_available`, `head_covers` cost) beyond how `deve-core` uses them.
- Next-base behaviour with real commands is deferred to P5-6 (decision 8); that deferral should be written into the implementation record.
- I did not check whether the docs track (`architecture.md`, the implementation record) has been updated.
