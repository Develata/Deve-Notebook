> Historical record. For current scope and status see [work/2-p5.md](../work/2-p5.md).

> Record. Review of P5-6 step 5's builder (`85f993ea5`, Codex-authored, `gpt-6.3-astra` high) by a fresh Opus subagent with the codex-reviewer charter. PASS, no blocker. By reading alone: the reviewer ran nothing. Claude fixed the three should-fixes and nits 1 to 3 and 5 in `3e6a1c0b1`, and ran a mutant for nit 4 (2-p5.md, step 5).

# Verdict: PASS

I found no BLOCKER. This verdict rests on reading alone: I ran no tests, mutations or measurements, so nothing below is confirmed by execution. Locations are file and function, because I did not record line numbers.

## Findings

### SHOULD-FIX 1: a base with more than 64 heads can walk the whole history under the writer transaction

- **Where:** `crates/deve-core/src/command/base.rs`, `membership`, called from `control.rs` `Action::targets` and `Context::control`.
- **Breaks:**
  - The brief's Cost section, and the 768 MB target in AGENTS.md.
  - The comment on `parents`: "costs the edits since the base and no history".
- **Cause:**
  - Above `PAIRS` = 64, any query for an ID outside `closure_L(B)` empties `pending`. That decodes every op in the closure, text payloads included, through `cut.op`, and keeps every ID in a `HashSet`.
  - A stale base always causes such a miss, because `parents` starts from C's heads.
  - A fresh base can also go deep. The walk is depth first, and an older candidate is usually not an explicit head.
- **Failing input:** an intent over 65 documents, base `heads_L(T ∪ D₁..D₆₅)`, a history of 1 M ops, and one later edit to any target. My estimate is about 1 M frame decodes and tens of MB or more for the set. Probing pairwise would take about 65 probes for each ID asked.
- **Fix direction:** bound the probes first and walk only past that budget, or prune the walk, for example by `heights`. Add a test that bounds `reads().bodies` for a wide stale base.

### SHOULD-FIX 2: a refusal loads B's tree from the whole unreduced multi-DAG base

- **Where:** `control.rs` `tree_preview` (`known: base.base.clone()`), then `document.rs` `Heads::refusal`, which calls `tree::tree(cut, &self.known, …)`.
- **Breaks:** the brief's "No quadratic step in the number of target documents".
- **Cause:**
  - `view_replica::load` probes the frontier's heads for each tree row until one covers it. A row outside B costs one probe per base member.
  - Each target document has its own creating move, so D documents give at least D rows against about D heads.
  - `doc.edit` reduces its base with `base::maxima` first. This path does not, so redundant members cost extra too.
- **Failing input:** an undo over D documents, where one document was trashed after B. The expected cost is on the order of D² probes.
- **Fix direction:** load at the tree's exact R heads at B, which is `base::parents` on C's tree heads. It gives the same tree view, usually from one head.

### SHOULD-FIX 3: no test covers either cost

- `wide_redo_includes_targets_below_auth_edges` uses 65 heads but checks only the result. It would pass with the full walk.
- The refusal tests count materializations, not membership probes, and use at most three target documents.

### NIT

1. **`base.rs` `parents`:** with more than 64 heads in one DAG, it walks that DAG's history even when every current head is in B. Those heads are already an antichain, so they could be returned directly. `doc.edit` has this shortcut (`same`); control does not.
2. **`Action::targets`, base of at most 64 heads:** an intent with N ops, all added after B, costs N header reads and up to 64N probes before `EmptyUndo`. It is linear, but slow at hundreds of thousands of ops.
3. **`candidate_kinds_and_invalid_reverts`:** it covers `Undo` and `Revert`, but not an `Anchor` sharing the intent. A builder that failed on a Repository-DAG member would pass. The code does skip that DAG.
4. **`tree::path` memo:** no new test has two target documents under a shared non-root directory, so a wrong cached answer for a shared ancestor could survive.
5. **Event-stream test:** it covers one text DAG only, not a tree subscriber or a multi-DAG undo.

## Checked by reading and found correct

- **Order:** containment, targets, authorization with the clock, G9 on every body, liveness, then text previews. `EmptyUndo` and `InvalidRevert` carry `Detail::None`.
- **Candidates and redo targets:** closure, branch visibility and kinds are right. An empty redo is `InvalidRevert`. `Revert` targets are built in raw ID order.
- **Heads and witnesses:** the descent gives the exact R heads at B for the tree and documents. `auth_deps` is minimal.
- **V3:** one grant at the highest edge over all targets. A valid grant with `UNDO_ANY` also has `UNDO_OWN`.
- **Liveness:** T₀ or T₁, the first dead document in raw order, the reason from T₀, and the detail matching S2 §2.3.
- **`visible_changed`:** maximal identity runs for text; parent, name and presence for the tree. Duplicates are not reapplied. Capacity is left to the signed trial.
- **`doc.edit`:** the moved code is equivalent. Only an internal corruption message changed.
- **`CommandCut::intents`:** key order, prefix bound and the seek past a DAG are right.
- **Memory shape:** one document replica at a time. The tree preview and membership set are dropped before the text previews.
- **Planned rows:** apart from NIT 3, I found a test for each `engine_undo_*`, `engine_redo_*`, `engine_control_*`, `engine_multi_dag_*` row and `engine_next_base_resend` whose assertions match its sentence, with a reopen where the row asks for one.
- **The brief's readings:** I found none that contradicts a signed sentence.

## Not checked

- Whether the suite passes, and the 16 negative controls.
- The actual time and memory of SHOULD-FIX 1 and 2.
- The oracle tests. They may already cover some of the gaps above.
- The kernel's own cost for a wide `Revert`, and the internals of `next_base` and the trial.
