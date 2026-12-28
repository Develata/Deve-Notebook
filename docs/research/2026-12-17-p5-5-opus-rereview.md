> Historical record. For current scope and status see [work/2-p5.md](../work/2-p5.md).

> Record. Narrow re-review of the fixes `f7a0ac4ed..ec7bf239a` (`b1e0accd2`, Codex; `ec7bf239a`, Codex with a Claude hunk, the page-1 probe, reviewed separately) by a fresh Opus subagent. PASS, no blocker. Under the stop rule: SHOULD_FIX 1 (`engine_next_base_alias` bound in `6458742df`; `engine_next_base_achieved` moved to P5-6 in `161dd14d9`); SHOULD_FIX 2 (a dated deviation note in 2-p5.md's implementation record); SHOULD_FIX 3 (`views_grants_rejects_unadmitted_frontier_head`, `6458742df`); SHOULD_FIX 4 (`views_anchor_tip_v2_width`, heavy, `161dd14d9`); the probe's second transaction removed by `Reader::request_detail_page` (`c0af1624f`); `replay_heads` without payload decode (`6458742df`). Local paths are shortened.

**Verdict: PASS, with no BLOCKER.** Fixes 1–7 are correct and I found no regression. Four SHOULD_FIX items remain: two concern the matrix, one the docs track, one test coverage. They do not affect code correctness, but two of them stop P5-5 from closing as things stand.

I worked read-only on `f7a0ac4ed..ec7bf239a` in `~/gitclone/Deve-Notebook-p5`. I built nothing and ran no tests, because `target/` is in use.

## Fix-by-fix check

1. **Older-version replicas are correct.**
   - `CacheKey::{Live, Fixed}` (cache.rs:20–24): with the derived enum order, `range(Live(k)..=Live(last))` in `update` (cache.rs:347) never reaches a `Fixed` key. So a `Fixed` key is never in `touched` and never takes a commit.
   - The `Fixed` hit needs no proof beyond its key (cache.rs:270).
   - The content is immutable. `closure_L(F)` is fixed once F is admitted, and `visible()` depends on the op alone (views.rs:21). Every gap, generation change, eviction and rebuild calls `clear()`, which drops the `Fixed` entries too.
   - Budget 0 returns before any key is built (cache.rs:260–263).
   - A non-current version never becomes current again, because R heads only grow between clears.
2. **Per-commit work is correct.**
   - A cache-wide `applied` replaces the per-entry position. That is sound because every gap path clears everything.
   - Untouched entries keep their heads, which still equal the current heads.
   - For `MAIN` admissions, `touched` matches the old filter `admitted ∋ key ∨ (target, MAIN)`.
   - The `missing`/`prior.chunks_exact(2)` pairing is aligned, including the `MAIN_TREE` push at cache.rs:365–367.
   - The "second update" fault point is still reached: in `update_failure` the document is unknown, so it is watched but not resident, which forces a live cut and two entry updates.
3. **R heads are equivalent to the old closure walk.**
   - History height is `1 + max(parents ∪ auth_deps)`, so ascending `visit_history` puts every R parent before its child.
   - `check_structure` rule 1 (views.rs:47–58) makes every parent of a visible op visible. Rule 3 (views.rs:62–73) puts a document's creating op in its L past and makes it visible on b. So the per-target walk in `scope_heads(all)`, keyed by visible creating ops in `closure_L(F)`, gives the same set as the old global set difference.
   - Membership still uses `covers_l`, so an op reached only through another branch stays in the closure.
4. **`identity.grants` is correct.**
   - At `Tip`, the governance heads equal the version.
   - At a Frontier or an anchor they are computed once and carried in the opaque in-process cursor.
   - A cursor of another query type answers `PageCursorInvalid`.
5. **The small fixes are correct.**
   - No `live_cut` runs when nothing is missing; `views_abbreviated_commit_updates_resident_views` proves it.
   - No rope is built past the available budget (rope.rs `from_view` stops early).
   - Unknown `DocId`s are not cached (cache.rs:248–255).
6. **The tests cover every bullet of the earlier review's item 1 and K12b.**
7. **`request.detail` is correct.**
   - The ledger's key, digest and fingerprint checks run first.
   - Ops page 0 answers `NoSuchPage`, and so does a detail shorter than 65,536 bytes.
   - For a detail of exactly 65,536 bytes, the page-1 probe is bound by the same fingerprint. Content cannot change between the two reads without the fingerprint changing, and any other answer is passed through.
   - The only callers outside tests are `deve-proto-bench`'s direct `Store::request_page` calls, which this change does not touch.

## SHOULD_FIX

1. **Two P5-5 rows can never close (docs/acceptance/flows.toml:744, :759).** `engine_next_base_achieved` and `engine_next_base_alias` are `due = "P5-5"` and `planned`, but their comments say P5-6 must do it. The README makes a `planned` row a lint error once its item closes, so P5-5 cannot close.
   - I do not re-raise the P5-6 deferral itself. Scope row C8 (2-p5.md:32) already says "P5-5 (read), P5-6 (test)", so the rows belong to P5-6.
   - The alias row's reason is weak. `next_base` returns `None` from the command variant alone, and reads.rs:555–561 already asserts it for `BranchAliasPut`. Only `BranchAliasRemove` is missing.
   - Repair: either move both rows to `due = "P5-6"`, or bind the alias row now after adding a `BranchAliasRemove` assertion to `views_next_base_projections_and_scope_reuse`.
2. **The docs track is out of date.** `git diff --stat main...HEAD -- docs` shows only `flows.toml`, but 2-p5.md:254 still says:
   - "an LRU of `(target, branch)`";
   - "Each entry carries its version proof (the target's exact R heads and the delivery position consumed)".

   The code now keeps `(target, branch, exact version)` entries proven by their key, and one cache-wide delivery position. AGENTS.md requires docs in the same commit as the behaviour. Repair: amend the "view cache" bullet, or add a dated deviation note to the implementation record, and get the owner's acknowledgement, since this is accepted plan text (D43).
3. **`engine_grants_no_branch` (flows.toml:726) is only half tested.** "Checks only admission of the heads" is shown only on the positive side: `{k1, r1}` and an anchor op are accepted. No test anywhere asserts that `identity.grants` refuses a head that is not admitted (`UnknownBase`). Repair: add `identity_grants(&At::Frontier(f(&w, ["tX"])), …)` before `tX` is admitted, expecting `UnknownBase`.
4. **`engine_anchor_tip_concurrent` (flows.toml:641) tests 31 anchors, not V2's 32,763.** The cited clause says "as P4b's vector V2", and no test in `deve-core` or the `deve-ledger` tests uses V2's scale. At that width each `contains` costs about 32k `covers_l` probes per op, the earlier review's V2 concern. Repair: add a heavy (`#[ignore]`, release) V2-width test, or reword the row to what is actually tested and record V2 as a P5-7 measurement.

## NICE_TO_HAVE

- **version.rs:147–157, `replay_heads`.** It decodes every op of the target in `closure_L(F)`, `Insert` text included, only to read `branch` and `parents`. This runs on the first page of every `At::Frontier`/`Anchor` branch read, on every `project_base`, and on `view.inclusion(all)` across all documents, even when the replica itself is a `Fixed` hit. Fix 3 meets the brief's wording ("other DAGs' payloads"), but only part of the earlier repair ("without decoding payloads").
  - Repair: filter by `AdmittedHeader.branch` first, then take the R-maximal elements with `covers_r`, in descending height, without decoding.
- **read.rs:772–784, the page-1 probe.**
  - It opens a second read transaction and copies a further 64 KiB just to test whether page 1 exists. 2-p5.md:262 says "Each page reads one short transaction".
  - The inline rule now lives in two crates: `receipt()` at requests.rs:244 and this probe.
  - Repair: a ledger method that applies the inline rule from `terminal.detail_bytes` inside the transaction `request_page` already opens (requests.rs:604). This changes P5-4's API, so it is the owner's call.
- **cache.rs:126–131, 281–283, 446: subscribing can make a document more expensive.** If the view fits the budget but view plus rope does not, `subscribe` drops the resident replica. After that, every page and every commit that touches the document runs a cold replay, plus a partial rope build of up to `available` bytes. Condition V holds and the old code behaved the same, but the case is untested and inverts the cache's purpose.
  - Repair: keep the view without a rope and remember that the rope was refused, if the "rope for live interest" wording allows it. Otherwise add a test that pins the current behaviour.
- **cache.rs:265.** `Arc::new(frontier.clone())` allocates O(|F|) on every non-current page, hits included. Two versions with the same document heads but different tree heads also produce duplicate replicas.
- **cache.rs:365–367.** After any `clear()`, an untouched `MAIN` tree is loaded at `previous`. That costs a `live_cut` and a cold tree replay on the commit path. When delivery retention is tiny, it can also turn every commit into a reset until a tree read happens. Repair: load an untouched missing key at the current cut, or lazily on the next read.
- **cache.rs:451–469.** Every commit runs `branch_tip` (a `maximal_l` call) for every watched key, not only touched ones. This existed before and is outside fix 2's scope, but it is O(watched) per commit.
- **Unknown `BranchId`s still churn the LRU** with `(doc, random branch)` copies of `MAIN` content, within the budget. This is N8's counterpart for branches.
- **`views_inclusion_tip_early_concurrent_and_rebuild` (pages.rs:164–167)** asserts only 2 of the 5 states at `Tip`. Asserting the whole vector, including `k1` as committed-after and not visible, and `tX` as unknown, costs nothing.
- **flows.toml:540, :556.** The comment "outside the authorized test cadence" is a scheduling note, not a reason. A `required` row may bind `external`, and P5-5 needs these two artifacts to close anyway.

## NEEDS_VERIFICATION

- I did not run the 14 new tests, the proptest extension, or `acceptance lint`/`check`. A grep confirms every bound test function exists.
- `views_post_commit_live_cut_io_…` reaches the `LiveCut` fault only because the subscribed document is unknown, and so not resident, when the command commits. The `Err` assertion would catch a change, but a comment in the test would make the dependency explicit.

## Bindings judged wrong or weak

- **Wrong `due`:** `engine_next_base_achieved` and `engine_next_base_alias` (SHOULD_FIX 1).
- **Weak:**
  - `engine_grants_no_branch` has no negative admission check (SHOULD_FIX 3).
  - `engine_anchor_tip_concurrent` falls short of V2's scale (SHOULD_FIX 4).
  - `engine_k1_view`: "hot" is shown only as Tip equal to the `{m}` page, and no work counter proves which reads were hits or cold loads.
- **Checked and adequate (the other P5-5 `required` rows):**
  - `repo_status`: all four fields are asserted.
  - The `{g7}` anchor tests, including reuse of the `Xab` base.
  - Inclusion going from unknown to committed-after.
  - `AN3` empty reads.
  - `AnchorBranchMismatch` and `UnknownBase`.
  - `A_tip` with a rebuild between pages.
  - History pages at sizes 1, 2, 3 and 50, with a rebuild and an append.
  - Tree list, export and resolve.
  - Rope pages starting past 0.
  - The three post-commit fault outcomes, with `StoreStopped` and the receipt after reopen.
  - The no-event cases.
  - The `request.detail` boundaries at 65,535, 65,536 and 65,537 bytes.
  - Condition V at budgets 0, tiny and unbounded.
- **`ipc_subscriber_queue_bound`** anchors to 2-s2.md §5.4 correctly.

## Not covered

- I did not run any test, mutation or measurement; every cost above is inferred from the code.
- I did not check `deve-ledger` internals beyond how `deve-core` uses `covers_l`/`covers_r`, `visit_history`, `request_page` and `receipt()`.
- I did not read all of `views_history_positions_heights_and_rebuild`, only its assertions.
- I did not check `events.rs` or `engine.rs` beyond the call sites.
- I did not check the remaining legacy or other-phase rows in `flows.toml`.
