# Independent review of the first draft (2026-12-22)

> Historical record. For current scope and status see [work/2-p5.md](../../work/2-p5.md).

A fresh Opus agent, given the draft, its sources and the contracts, without the author's doubts. Same model family as the author, so not a cross-model review. Its report follows, unchanged except for local paths. Section and line references are to that first draft, which knew only the named form.

# Review: deriving `B` from `C` (`2026-12-22-stale-base/README.md`)

**PASS / no blocker.** The algorithm and its proof held against the code and a prototype. The problems are in the cost claims, the memory claim and the list of signed texts. Fix SF1–SF3 before the owner reads the document.

## SHOULD_FIX

**SF1. "The good case is the common one" (README:99, 103–104) is not measured, and S1 contradicts it.**
- **Wrong source:** the row "Ordinary edits since `B`: 2 / 2" is the "plain base check" row of `counts.md`. That row belongs to the constructed rewrite, before the delete bound is applied.
- **Real trigger:** any delete of one old character in `C \ B`, not "an old block".
- **S1, `B` one op behind, over all 166,296 ops:** `w` has median 682. It exceeds 1,000 for 46% of the ops and 10,000 for 34%.
- **C2, each sampled op's own parents as `B`:** median 18, maximum 423.
- **The project's own load:** half of spike 2's small agent edits delete 1–20 characters at a random position (`spike2/load.rs:701-704`).
- **Who pays:** not only edits already on their way. A client whose next base is `heads_L(B ∪ ops)` pays on every edit until it takes a newer base.
- **Two concurrent deletes of one recent character** can set `low = 0`, which forces a full rebuild. In the prototype, `w` was 2,002 of 2,002.
- **Undo of old text** also gives a large `w`, and the README does not name it.
- **Time is not "`w` ops" (README:95).** Interleaved branches add prepare moves: 1,000 type-ahead rounds gave `w` = 2,001 but 1,002,001 moves and 68 ms. One live apply at that divergence costs about the same.
- **The direction survives.** `diff_since` on S1, one behind, took 0.24 ms median, 11 ms p90 and 15 ms at most (48 samples, busy machine).
- **Fix:** replace the row and both bullets with these distributions. Keep "remember deleted characters" (README's alternatives table) as a live follow-up.

**SF2. The memory claim (README:106) is false on C2.**
- With `B` at the first op (147,150 records), the peak was 25.9 MB. The whole C2 replica is 23.6 MB.
- S1 gave 15.8 MB against 24.9 MB.
- **Fix:** state about 175 bytes a record on C2, and "about one more replica at worst".

**SF3. The signed-text list is incomplete, and one proposed clause has no meaning.**
- **S1 §8 clause (README:126):** a replica at `B` holds none of `C`'s new characters, so "their order relative to `C`'s equal that replica's" is undefined. Say: "and their order among `C`'s characters is `ReferenceText`'s order at `C`".
- **"Its contract, trigger outcomes … stay" (README:128) is untrue.**
  - The contract lists every character of a slot, hidden ones included (`2-p5.md:158,160`). `diff_since` omits those hidden in both versions.
  - The trigger says "never called" outside its condition, with a zero-call counter (`:159,161`, control at `:343`). `diff_since` runs on every stale edit.
- **Touched but not named:**
  - `2-s1.md:425` ("and a stale base").
  - `2-p5.md:13`, `:245`, `:324`, `:351` (`nv1`'s "replay of `B`" phase), `:355` (`hidden_order`), and owner items 6 and 10 (`:433`, `:437`).
  - D70.
- **Rows whose quotes do not stay true (README:143):**
  - `library_hidden_order_runs` (`flows.toml:2601`, control `:2607`, four `order_in_slot_*` tests).
  - `engine_hidden_order_measurement` (`:4549`).
  - The control of `engine_partly_hidden_model` (`:2588`) mutates code that goes away.
- **Public surface:** the ledger also loses `TextView::full_order`, two re-exports, the `OrderInSlot*` points and two hook counts.

**SF4. The list alone does not give `B`'s runs; the consumer must re-join them.**
- S1 §3 merges consecutive offsets into one `Run` (`2-s1.md:146`). A `New` inside a deleted run splits `Lost`.
- Vector I6-5 gives `Lost(1,2) New Lost(3,1) New Lost(4,1)`, where `B` has one run. This happened in 11,950 of 65,289 random bases.
- Without re-joining, `missing` gets extra entries, and so the receipt bytes and fingerprint change.
- **Fix:** say so in the table at README:62 and in step 2, with I6-5 as a detail vector.

**SF5. The README does not say who computes `heads`.**
- Today the base loads from the L heads, `heads.known` (`edit/mod.rs`). `base::parents` runs only after the refusal check and the grant selection.
- Those L heads can name ops of other targets. Passed to `diff_since`, they give `LogCorrupt`, which stops the writer.
- **Fix:** state that `base::parents` moves before the range check, and that refused edits then also pay its descent (one op body per op of `C \ B`).

**SF6. "Needs no approval" item 1 still has a gate.** It changes `deve-ledger`, so `AGENTS.md` requires property or differential tests and a cross-model review. README:147 names only the kernel change.

## NICE_TO_HAVE

- **The walk:** answer `LogCorrupt` when a base record's two visibilities differ. That check caught the missing delete bound in the prototype. Also say which `event` the error names; the type documents it as "the event being replayed".
- **Item 2:** a view too large for the budget should still be dropped before the trial, as now. Otherwise it overlaps the judging replica.

## Checked and found right

**Prototype:** `diff_since` as designed, 65,289 bases over 2,500 random histories, on three replica builds. The bases included empty, `C` itself, one behind, `C` without a middle op, and 13,585 non-antichains. Histories had undo, redo and revert.
- The list equalled `ReferenceText`'s order and visibility in every case, both as designed and forced to the empty prefix. The reference also matched a cold trusted replay at `B`.
- The design lowered the base in 13,424 cases.
- A port of `compare.rs` gave identical `B` rows, slots and inner gaps on 198,071 splices, 35,445 of them with an inner gap. `detail.rs` and `build.rs` read only those and `C`'s runs.
- All six item 6 vectors pass, X2 included.

| Negative control | Bases failed |
|---|---|
| No delete bound | 6,734 |
| Bound taken from `B`'s deletes | 6,399 |
| No undo check | 5,922 |
| Prepare and effect swapped | 49,256 |

**By reading:**
- Each proof step matches B1, B2 and points 4–5 of the module docs. `low = 0` is safe, only slow.
- The replay counts, the 56% figure and the 74 / 281 ms maxima match `counts.md`.
- The "undo the visible edits" counterexample is right.
- Both no-approval items stay inside the signed contracts: the key check is a pure function of 32 bytes, and budget 0 still keeps nothing.

## Not checked

- Whole-text diff and full detail bytes end to end, the `k1` branch case, the tree, and the engine or ledger with this change.
- Quiet timings, `VmHWM`, Linux.
- `w` on C2 was sampled over the second half of the trace only.

Prototype: `<scratch>/stale-review/`
- The kernel part is `ws/crates/deve-crdt/src/text/egwalker/since.rs`, with the walk in `walker.rs`.
- The tests are `ws/crates/deve-crdt/src/text/reference/since_tests.rs` and `ws/crates/deve-crdt/tests/since_peak.rs`.
- The S1 figures come from `trace_w.py`.

I changed nothing in the repository.

# Second round, narrow: the unnamed form and the fixes

The same reviewer, on the revised text. Its points are worked in after it, without a further round.

**PASS, no blocker.** The new form is correct on every check I ran. Two statements in the README are wrong and should be fixed before the owner reads it.

## SHOULD_FIX

**1. A `--merge` commit does not need names.**
- **Evidence:** `success()` in `detail.rs` writes only `(splice_index, lo, hi, reason)`, and tag `0x0004` has that layout (`2-s1.md:205`). Only a refusal's hunks list `missing`.
- **What is wrong:** the needs table ("a `--merge` receipt lists") and the bullet "a `--merge` over a conflict" send these commits to `diff_since_named`, which costs 11 ms at p90 on S1. That also contradicts the README's own step 2.
- **Fix:** ask for names only for a refusal's detail (an ambiguous `--merge` slide included) and for a whole text. The P5-7 `hidden_order` row should then time `diff_since` for `--merge` commits.

**2. Four rows change, not "three".**
- **Evidence:** `commands_step3_tests` (`flows.toml:2631`) lists `slot_trigger_zero_and_shared_once`. That test checks the `QUERIES` counter (`tests.rs:471-488`), which the proposal removes.
- **Also reword:** the outcome of `engine_hidden_order_measurement`, not only its quote.

**3. The S1 §8 clause does not fit the unnamed form.** The clause allows a derived view if "its visible characters … equal" the replica's. The unnamed form never produces a `Lost` character that has no name.
- **Fix:** "whatever the command reads of `B`'s view equals what the defined replica gives".

## NICE_TO_HAVE

- **"The same runs"** is true per character, not per run. A nameless `Lost` run can span several inserts (16,954 cases in my run). The doc should say that a named run covers consecutive offsets of one insert, and whether adjacent `Lost` runs are merged.
- **"At most 74 ms" on S1** is the rebuild alone, from `counts.md`. My whole-history call on S1 took 97 ms under the counting allocator.
- **Still open from my first report:**
  - which `event` the `LogCorrupt` names;
  - that a view too large for the budget is dropped before the trial (fix 2);
  - fix 1 is a `deve-ledger` change, so the README should say it needs property or differential tests.

## Checked and found right

- **The author's test was too weak.** It checked only the `k` the design chooses, and accepted any `Lost` without a name.
- **Stronger test added:** `since_every_admissible_base` in `stale-geo`, applied by `every.py`, output in `every2.txt`. It takes every critical `k` up to the chosen one and checks:
  - kinds, lengths and order against `ReferenceText`;
  - names present exactly when the character is at or after `k`;
  - slots and inner gaps against the old comparison.
- **Result:** 59,150 versions and 276,742 (version, admissible `k`) pairs, with no difference. 25,480 versions had more than two admissible `k`. 15,358 lists had a named and a nameless run side by side. Of 232,774 `k` that fail the base check, 229,299 gave an error (the negative control). It ran on one replica build only.
- **Splices that go through need no names:** `gap`, `dirty`, `ranges`, `success()` and `build.rs` use only positions, slots and gaps.
- **SF1, SF2, SF4 and SF5** are answered. SF3 is answered except points 2 and 3 above. SF6 is covered by the Reviews paragraph and D92.
- **Figures:** every cell of the cost table and of the table under "Why it is right" matches my outputs, `counts.md`, `traces-count.txt` and `rand0.txt` to `rand3.txt` (154,161; 15,115; 116,838).

I changed nothing in the repository. My additions are under `<scratch>/stale-geo/`: `every.py`, `every1.txt`, `every2.txt`, and the patched `ws/crates/deve-crdt/src/text/egwalker/since.rs` and `ws/crates/deve-crdt/src/text/reference/since_tests.rs`.
