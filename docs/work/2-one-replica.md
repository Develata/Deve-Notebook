# Phase 2: one shared text replica

- **Status: parked by D110** (owner, 2026-12-24: "先停，只做第一步"). **Draft r3, unsigned. One blocker is open: R3-B1,** in "On a damaged store". Nothing of this is built. Run A measures with P6's step 1 alone.
- **To take it up again,** in this order:
  1. The owner decides whether step 2 is still wanted, with run A's figures.
  2. The owner decides R3-B1 (point 7): the promise for each changed call site, or for the whole answer. The rest of "On a damaged store" and T6 follow from it.
  3. The code citations and the amendments are checked against `main` of that day: the draft was read before P6's step 1 was merged.
  4. The corrections made after the third review are not reviewed. One more review needs the owner's word, since two rounds in a row had blockers.
  5. The other owner points at the end.
- **Evidence:** three reviews, how each finding was closed, the scratch test and its logs, in [`docs/research/2026-12-24-one-replica/`](../research/2026-12-24-one-replica/README.md).
- **Phase:** 2, work item P5. It follows P6's step 1, which removes the stream's replica.
- **Read at** `cb827c11d`; every line number is of that commit.
- **Marks.** **[O]** observed: read in the signed text or the code, or run. **[I]** inferred: follows from marked statements by the argument given. **[U]** unverified.

**Result.** The judging replica and the live view of a text can be one object. The `Store` owns it. An op is judged in a text that is in memory and shows its branch. If there is none, one is loaded, as table J says: `MAIN` for an op on `MAIN`; for a proposal's op the proposal's own text if it must report, else a replica of all branches. Whatever a transaction does not commit is dropped. No stored byte and no op format changes. Two signed rules do change: the trusted entry may take rows of its own write transaction (S1 §9), and P2d's A3 counts are split accordingly.

## The object

`L(d)` is the log of document `d`: the admitted ops at `seq` 0, 1, …, `next_seq − 1`. A **key** `κ` is a branch or `All`. `shows(κ, c)`, for an op written on branch `c`, is true if `κ = All`, `c = MAIN` or `c = κ` (`views.rs:25`). For `n ≤ next_seq`:

- `V(d, κ, n)` = the ops of `L(d)` with `seq < n` that `κ` shows;
- `R(d, κ, n)` = the state after applying `V(d, κ, n)` in `seq` order, with the position `n` and the totals of **all** ops with `seq < n`, shown or not.

**State** means: the visible characters with their identities, the undone set, the control state, the frontier, the application order, the totals and `n`. It does not include the walker's cache or how its records are cut, and it says nothing about reports. Those are C5's.

A **live text** is a value in state `R(d, κ, n)`. One function makes and moves it:

```text
advance(live, rows, sink):   for each row of L(d) from live.seq on
    count it in the totals; if live.key shows it, apply it (trusted entry) and report to sink
    live.seq += 1
```

A cold load is `advance` from the empty state. Judging `e` is one checked apply; if `e` is admitted, it is counted and `seq += 1`.

## Claims

### C1. Locality

**Claim.** Let the store be sound: the log and the R index hold what the rules wrote. For every text op `e` of `d`, not yet admitted, and all finite sets `S`, `S'` of admitted ops of `d` that contain `parents(e)` and are closed under own-DAG parents: the kernel gives `e` the same verdict in a replica of `S` as in one of `S'`, the error's fields included. `CapacityExceeded` is excepted.

**Proof.**

1. Let `P(e)` be the closure of `parents(e)`. Then `P(e) ⊆ S ∩ S'`. [I]
2. The verdict is a function of `e` and `P(e)`:
   - `Insert` and `Delete` are interpreted at the version `text_parents`, and `OutOfRange` compares with that version's visible length (`1a-semantics.md` §2). [O]
   - `EmptyUndo` and the kernel's `InvalidRevert` read candidates, covering and effect in `replay_past(e)` (`1b-undo.md` §1–3). In the store `InvalidRevert` is already decided at stage 9; from the kernel it means a damaged store (`engine.rs:384–390`). [O]
   - The state at a version depends only on its set of events (`1a-semantics.md` §1). [O]
3. `DuplicateEvent` and `MissingParent` cannot occur, and the order of the errors is fixed. [O]
4. The optimized kernel must equal these definitions on every input (`1a-semantics.md` §2, `1b-undo.md` §3.3). That is a tested contract, not a proved one, and C1 holds for the code as far as it does. [I]

**In the code** [O]: the kernel looks for candidates in its own store (`egwalker.rs:1251–1325`) and asks which lie in the past: for the critical prefix it answers itself (`egwalker.rs:1664`), for the rest it asks the store's R index. The one verdict taken from the whole replica is `has_room`, which is capacity.

### C2. Closure

**Claim.** For every `d`, `κ`, `n`: `V(d, κ, n)` is closed under own-DAG parents, and `seq` is a causal order of it. If `e` targets `d`, is written on `c`, passes stage 9, and `κ` shows `c`, then `parents(e) ⊆ V(d, κ, next_seq)`, where `next_seq` is the position at the judgment, earlier admissions of the same transaction included.

**Proof.**

1. Let `p ∈ V(d, κ, n)` and `q ∈ parents(p)`. Stage 7 required `q` to be admitted first, so `seq(q) < seq(p) < n`. A log is a causal order (`2-s1.md` §3). [O]
2. For `κ = All` that is enough. For a branch, stage 9 required `branch(q) ∈ {MAIN, branch(p)}`, so `κ` shows `q`. This is "views are replayable", (i), of `1b-b5.md` §B.3, for a log prefix. [O]
3. The last part is steps 1 and 2 with `p = e`. [I]

**In the code** [O]: `rules::before_apply` runs stage 7, then `views::check_structure` (`rules.rs:83–95`, `views.rs:55`), before `Engine::judge` touches a replica.

**So any live text that shows an op's branch, at the current position, gives the verdict of today's judging replica,** capacity apart. [I]

### C3. Capacity

**Claim.** With the totals of all rows in each live text, an op is held exactly when it is held today.

**Proof.** Stage 12 counts events, inserted characters (hidden ones too) and parent links on every branch. Let `U` be these totals, `V ≤ U` the kernel's own (`has_room`, `egwalker/store.rs:557`, counts the same three units), `Δ` the op's, `L` the limits, `M = u32::MAX`. Today the kernel holds all branches, so an op has room iff `U + Δ < L` and `U + Δ < M`. In a view the kernel checks `V + Δ < M`, and the store checks after it (`apply_checked`, `engine.rs:663`). With **`U + Δ < min(L, M)`** as the store's check, the two are equal, and the kernel's follows from it. [O, I]

- The `min` is needed: `Limits` are `u64` and may exceed `M`. It applies only to this check. The stored limits, and their comparison at open, stay as they are.
- An invalid op is still `rejected` before the capacity check, and a held document still holds later ops without a kernel (`engine.rs:306`). [O]
- A cold load already reads and decodes every row (`engine.rs:843`, `view_replica.rs:438`), so counting rows that are not shown costs no read. `events == seq == docs.next_seq` stays the check of a load. No stored format changes. [O]

### C4. State and reports through every end of a transaction

**Invariant O (state).** Between transactions, on a handle that is not stopped, every resident live text of `(d, κ)` is in state `R(d, κ, next_seq(d))` of the last committed state. Absence is always allowed.

**Invariant W (reports).** Let a commit whose hand-over succeeds ("After the commit", step 5) move `next_seq(d)` from `n₀` to `n₁`. Every branch `b` that **must report** `d` hands over, once, the runs of exactly the rows of `[n₀, n₁)` that `b` shows, in `seq` order, as an update of `R(d, b, n₀)` reports them. A branch that **may report** does the same or hands over nothing. If it shows none of them, its list is empty. Without a commit, or if the hand-over fails, nobody hands over anything.

- **Must report:** the views in `deve-core`'s `Interest`, which `Views::update` loads today if they are absent. Only `Engine::subscribe` fills it, so in the product this set is empty now. [O]
- **May report:** the views with P6's mark. If one has no report, its stream falls back to the replay.
- `All` never reports.

**The discipline:**

- **D1.** A transaction changes a live text only after it took it out of the cache, by a move. It has at most one working text for each `(d, κ)`, whoever took or loaded it: `prepare`, a delivery or a wake-up.
- **D2.** Before a live text judges, it is advanced over the transaction's own rows to the current `next_seq(d)`.
- **D3.** It goes back only when the end is known: after `commit()` returned `Ok`, or after an abort without an error.
- **D4.** If the transaction's ops are not committed, it goes back only if it had no successful apply since it was taken and its `seq` is still `n₀`. Otherwise it is dropped. A refused apply does not count, and no other op's refusal matters. A trusted apply under D2 does count.
- **D5.** After a commit, for every document in which the transaction admitted an op, every live text that was resident or taken, and is not dropped, is advanced to `n₁`. **The store does this from its own admissions, on every write entry.** It does not ask for a `CommitInfo`.
- **D6.** An error after judgment started, and every stop, empties the cache.
- **D7.** After a capacity hold the judging text is dropped at once, with its runs.
- **D8.** A live text of a branch collects the runs of its rows in `[n₀, seq)`. A load inside or after the transaction runs to `n₀` without a sink, then on with one.
- **D9.** After a commit with a hand-over, a branch that must report `d`, shows a row of `[n₀, n₁)` and has no live text gets one by a load from the committed rows, under D8.

**Lemma (one step).** Let `X` be in state `R(d, κ, n)` with `n = next_seq(d)`, and let `κ` show `e`. If the checked apply succeeds and `e` is admitted, `X` is then in state `R(d, κ, n+1)`.
*Proof.* `admit` writes `e` at `seq = n` and increments `next_seq` (`engine.rs:395`). `settle` judges and admits one op before it judges the next (`engine.rs:450`), so no row comes between. The checked and the trusted entry run the same `apply_event`; the checked one adds the judgment and, on a refusal, moves a kept walker back (`egwalker.rs:1434`). So both give the same state. This does not use C5. [O, I] ∎

**O holds.** By the lemma and D2, a taken text is always in state `R(d, κ, seq)` for the transaction's own log, except after an apply that no row follows. That happens at a hold, where D7 drops it, or at an error before the row is written, where D6 does. If the transaction commits, its log is the committed one, and D5 finishes. Every admitted text op was judged in some live text of its document, so the store's own working set names all documents that D5 needs. If not, a text that D4 keeps holds no row at or above `n₀`, and the log below `n₀` never changes. [I]

**W holds.** `seq` only grows, and each row is applied and reported in the step that passes it, by the judge or by `advance`. So by D8 a live text of `b` always holds the runs of the rows of `[n₀, seq)` that `b` shows, each once. D5 takes it to `n₁`. A text that was dropped took its runs with it, and D9 makes them again from `n₀` on committed rows. By C5 they are the same runs, whoever applied the row. [I]

**A hold in a transaction that commits** (review B1): `MAIN` holds `a`; branch `P` has deleted `a`. One delivery brings `m = Delete(0,1)` on `MAIN`, admitted, then `h = Insert`, which the store's limit holds. `h` may also be parked and woken by `m`. `MAIN`'s text is dropped at `h`, but `m` is committed and must be reported. D9 loads `MAIN` at `n₀` and advances it over `m`. `All` could not serve: there `a` is already hidden by `P`, so `m` changes nothing. A held document does not reach the kernel again in this transaction (`engine.rs:306`), so it drops one text at most; another document may hold on its own.

**The ends** [O for today's code, I for what is kept]:

| End | Live texts | Reports | Code today |
|---|---|---|---|
| Commit with admitted ops, no hold | kept, D5 | W if a hand-over succeeds, else none | `command.rs:260`, `settlement.rs:293`, `mod.rs:689` |
| The same, with a hold | the judge is dropped (D7), the others kept, D5, D9 | the same | `engine.rs:346–355` |
| Commit of a delivery that admits no op of the document (parked, refused, held) | kept, unchanged; at a hold the judge is dropped | none | `mod.rs:688` |
| The trial is refused or `waiting`; its ops are restored and a record of the request is committed | D4 for each text, over the whole trial: a first op refused and a second one applied drops it | none | `command.rs:223–260`, `settlement.rs:258–295` |
| Commit without an admission (alias, already achieved, a refusal before the trial) | what `prepare` loaded is kept (D4) | none; no position consumed | `commits.rs:381` |
| An abort without an error: duplicates, a known receipt, not initialized, `Unrecorded` | D3, D4: an unchanged text is kept | none | `command.rs:177–202`, `mod.rs:683` |
| The signer fails | D4 | none | `command.rs:227` |
| The diff check fails (`DiffDefect`, the caller sees `BuilderDefect`) | the store sees `Unrecorded`, so as there. `deve-core` keeps no tree, as today | none | `command/edit/mod.rs:248`, `deve-core/engine.rs:241` |
| Any other builder defect: a missing dependency, a parked op without an explanation | an error, as in the next row | none | `2-p5.md`, l. 181–187 |
| `StoreCorrupt`, a storage error, a failed commit | all dropped, the handle stops (D6) | none; if the commit stands, see "After the commit" | `mod.rs:588` |
| A reader stops the handle, during a write or between two | nothing is lent from then on; the cache is emptied at the next write's exit or at close | none, unless the hand-over had already succeeded (step 5) | `stop.rs`, `mod.rs:581` |
| A rebuild that commits | all dropped, always: they were judged with the old R rows | none; `Ok` is the notice. Cursors of the old generation are invalid. `deve-core` takes the new position at once (`cache.rs:468`), so later commits follow the ordinary rules, and the next one need not be a reset | `rebuild.rs:57` |
| A rebuild that fails: ordinary error before its commit | all kept, the old state stays | none | `rebuild.rs:51` |
| A rebuild that meets `StoreCorrupt`, fails in its commit, or cannot load the tree after it | all dropped, the handle stops | none | `rebuild.rs:51–70` |
| A rebuild commits, then `deve-core` cannot read the new tip | all dropped, the handle stops | none | `deve-core/engine.rs:279`, `cache.rs:468` |
| Create, open, recovery, a limit raise at open, close | the cache is empty at the start; a raise ends like a delivery | as a delivery | `lifecycle.rs:185`, `mod.rs:567` |

Write transactions that touch no text (request chunks and expiry, `meta`) change no live text. Test entries that damage a store on purpose are outside. `metrics_take_replica(doc)` takes the text under the key `MAIN` out for good, which is an eviction.

**Why D5 must not ask for a `CommitInfo`** (second review, B2). `CommitInfo` is built only where it was asked for: by a command, the product's delivery slice, a bootstrap and an open. `deliver`, `deliver_batch`, `deliver_queued` and `settle_signed_entry` admit ops, consume a delivery position and return none (`commits.rs:462`, `mod.rs:444–507`, `settlement.rs:239`). [O] If D5 waited for it, a text of `P` would miss `MAIN`'s new op after a plain `deliver`. A `CommitInfo` decides one thing only: whether there is a hand-over to `deve-core`.

**D2 is a new duty.** An op on `MAIN` admitted earlier in the transaction is missing from a text of `b`, or from an `All` used before, until D2 brings it. Without D2 a later op with that parent meets `MissingParent`, which stops the store on valid input. [I] D2 feeds the trusted entry rows that are not committed yet. Today's rule forbids that; see "What it amends".

### C5. Reports do not depend on who applied the row

**Claim.** For a row `e` that `b` shows: the list a checked apply on `R(d, b, n)` reports equals, after `join`, the list a trusted apply reports on any replica in that state.

**Proof.**

1. **The changed characters** and their direction are given by the states before and after `e`, so by the one-step lemma they are equal. Each changes once, by the net effect of the whole op (`apply_eff_flips`, `walker.rs:1218`). [O, I]
2. **Their order** is fixed by the state too: an `Insert` is one run; a `Delete` takes its targets in document order (`walker.rs:1057`); a control op takes them by character number, which is application order (`apply_eff_flips`, `change_eff`, `walker.rs:1315`). So the list of single-character edits, positions included, is a function of the state and `e`. This is why "the same set of ops" is not enough, and `seq` order is. [O, I]
3. **What can differ** is how that list is cut into edits, since the walkers' records are cut differently. Both entries then merge deletes with the same cascade (`report`, `egwalker.rs:978`; `coalesce_deletes`, `reporting.rs:146`), and `join` (`stream.rs:238`) merges inserts. It remains that cuts do not show. [I]
   - **Inserts.** A control op's edit lies within one insert op: records of characters are merged only within one op (`mergeable`, `walker.rs:443`), and the one opaque record that can cover several, the base, is never a control op's target (base check, `egwalker.rs:1371`). Its pieces follow each other with adjacent offsets and positions, so `join` restores it.
   - **Deletes of a `Delete`.** Positions never go back, so two neighbours merge exactly if their positions are equal, and the pieces of one edit have equal positions. So cuts do not matter.
   - **Deletes of a control op.** Let an edit remove `c₁…c_{m+k}`, neighbours in one insert and in the visible text, whole or cut after `c_m`, and let `T` be the delete before it. By the merge rule the two forms can differ only if `T` closed the gap between `c_m` and `c_{m+1}`. Then `T`'s characters stand between two consecutive characters of one insert. In the tree of `1a-semantics.md` §2, `c_{m+1}` is the right child of `c_m`, so they descend from one of the two, and their insert saw that insert. So their numbers are larger, and a control op, which goes by number, removes them later, not before. The same excludes it at each further step of the cascade. ∎

The review's example, `Delete(1,1), Delete(0,2)` against `Delete(1,1), Delete(0,1), Delete(0,1)`, is the excluded case. The proof rests on the kernel's correctness, as C1 does. The second review checked the three cases against the walker and found no gap.

**For a whole commit** the rows come in `seq` order, the order of `commit.admissions`. `join` merges neighbours only, so the joined list of a commit depends only on the joined list of each row. Change lists are therefore joined wherever they are kept. `Views::update` hands on raw lists today (`cache.rs:685`); after this change they are joined, so a text delta may be cut differently with the same content. The viewer joins by itself, and `Engine::subscribe` exists only under `testkit`. [O]

### Evidence

A scratch property test on this commit [O], kept [outside the build](../research/2026-12-24-one-replica/README.md); part 1 would bring it in as T1. It has the checked entry with the product's run sink, and an oracle that uses `ReferenceText` alone: it lists the changed characters one by one in the order of C5, step 2, and applies the merge rule to single characters.

| 1,000 random histories, 1 to 4 branches | |
|---|---|
| Ops judged by `ReferenceText`, in their own past alone, in the union, and in every view that shows them | 67,413: 47,587 admitted, 10,039 `OutOfRange`, 7,748 `EmptyUndo`, 2,039 `InvalidRevert` |
| Verdicts that differed; refusals that reported a run or changed a view | 0; 0 |
| Lists compared for an admitted op and a view: judge, update, cold replay, a text that judges its own branch's ops and is fed the others, and oracle | 92,446, of which 44,859 in a view of another branch than the op's; 0 differed |
| The union's list differed from the view's | 45,252 |
| Lists of control ops that would differ if characters went by `OpId` instead of application order | 2,503 |

- **`OpId`s:** a third of the histories each has them descending, random and ascending. The second review found that r2's were ascending in every history, so its run said nothing about the order. Its example is a test of its own: `a` (larger `OpId`), then `b`, then `z` between them, then the undo of `a` and `b`. It reports `D(0,1), D(1,1)`.
- **Cuts were forced:** every edit of the judge was cut into single characters before the merge. This tests the normal form; it does not show which cuts real walkers make. 204 update lists needed `join` without it.
- **State** means here: visible characters, undone set, control state, frontier. The application order is seen only through the reports. Totals and `seq` are the store's, for T2.

**Controls,** each with its first failing assertion, all of them comparisons:

| Control | First failure |
|---|---|
| no merge of deletes | seed 1, step 14, judge against oracle: five `D(0,1)` for `D(0,5)` |
| no `join` | seed 1, step 13, judge against oracle: four inserts of one character for one of four |
| the oracle sorts by `OpId` | the review's example: `D(2,1), D(0,1)`; and seed 3, step 67 |
| an op on a proposal judged in `MAIN`'s text | seed 1, step 18: `MissingParent` for `Ok` |

- **Not covered:** the store, transactions, capacity, long documents, an outer `LogCorrupt`. The judge and the oracle share the merge rule, since that rule is the definition of the normal form.

r1 cited 166,392 comparisons as judge against update. That was wrong: they were update against a cold replay, and the judge was compared in 85,743 of them, through the old per-character form.

## Which live text judges

**J.** The live text that judges an op is, in this order:

| | An op on `MAIN` | An op on a proposal `b` |
|---|---|---|
| 1 | a text of the document that the transaction already works on | the working text of `b`, else of `All` |
| 2 | a resident text of the document | the resident text of `b`; if `b` must report, it is loaded |
| 3 | `MAIN` is loaded | the resident `All`, else `All` is loaded |

- If several texts qualify for an op on `MAIN`, in row 1 or 2, the order is `MAIN`'s, `All`, then the branches by ID. It is fixed because a judgment renews the text's age.
- Every text of a document shows `MAIN`'s ops, so the left column needs no test. By C1 and C2 each choice gives the same verdict.
- **The key follows from the request.** `All` is loaded only for an op of a proposal, and no text is ever renamed. A document that is only edited and read on `MAIN` therefore has one text, without a special rule. A read of `P` loads `P`'s text even if `P` has no op of its own, and a proposal's first op loads `All` even if it is then refused.
- **At most two loads for judging,** `MAIN` and `All`, for a document whose ops come from `MAIN` and any number of branches that nobody uses. A branch that must report adds its own, as today.
- **The first op of a proposal** (second review, B1): `MAIN` inserts `a`, then `P` inserts `x` after it, in one delivery or in two. The text `MAIN` cannot judge `x`, as it does not show `P`. `All` is loaded, from the transaction's own rows, and judges it. `MAIN` stays at `a` and only counts `x`.

J touches neither D4 nor W: D4 asks the same of every text, and a branch's text reports for itself whatever it judges.

### The variants

- **A:** the union always judges. It is also `MAIN`'s view while the document has no op outside `MAIN`.
- **B** (r1): always the view of the op's branch. The union only as a fallback for a second load in one transaction.
- **C:** the table J.

**Loads** (each a replay of the document's `N` rows) **and resident copies after it** [I]. Assumed: the budget is unbounded unless stated, what a row names as resident is all that is resident, every transaction admits an op unless stated, and nobody must report unless stated. `k` is the number of proposal branches with ops, the first one included.

| Load | Today, after step 1 | A | B | C |
|---|---|---|---|---|
| Only `MAIN` ops, edited and read | 2 copies | 1 | 1 | 1 |
| An agent edits `b` by commands, people edit `MAIN`; `MAIN` and `b` resident | 3 copies | 3 | 2 | 2; 3 while an `All` from an earlier delivery is still resident |
| The first proposal op, delivered to an unread branch; `MAIN` was edited and read | no load, 2 copies; 1 load if only the view was resident, not the union | no load; the shared object goes on as the union, and `MAIN` loads again when it is used | 1 load; 2 copies | 1 load; 2 copies |
| Then ops for the other `k − 1` unread branches, one transaction each | no load, 2 copies | no load, 1 copy, and `MAIN`'s again when used | **`k − 1` loads, `k + 1` copies in all** | no load, 2 copies |
| Nothing resident, no reader; ops on `MAIN` first, then on `k` branches, in one transaction | 1 load, 1 copy | 1 load, 1 copy | 2 loads, 1 copy after it | **2 loads, 2 copies** |
| Budget 0, one op on `MAIN` admitted, `f` branches that must report | `1 + f` loads | `1 + f` | `1 + f`, or `f` with `MAIN` among them | as B |
| Then a hold on `MAIN` in the same transaction | no more | no more | 1 more if `MAIN` must report | as B |

- **Copies.** B has at most `k + 1`, if no other branch is read. C has the branches somebody used or read, plus `All`, plus `MAIN` if one of its ops was judged when no text was there. An `All` that no longer judges is still advanced by D5, but its age is not renewed, so the LRU evicts it before texts in use.
- **C's cost above today's: sync of a document that nobody reads,** with ops on `MAIN` first and then on proposals. It takes one more load, and it keeps `MAIN` and `All`, both renewed as long as both kinds of op arrive. If the proposal's op comes first, `All` judges everything and it is one load and one copy, as today. The budget bounds the copies; the second load happens once while both stay resident, and at budget 0 once in each such transaction.
- **Applies.** Each admitted op is applied once in every resident text that shows it, `All` included while it is resident. Today that is the union and the views; in B there is no union between transactions.
- **Code.** B already needs the key `All` inside a transaction, with rules when to load and drop it. C makes it an ordinary entry and removes those rules.
- **Proof.** C1, C2, O and W are stated for a key, so C costs one word in each. A needs no C1 for branches, but needs W all the same, because the union cannot report for a branch.
- **Risk.** In C the kind of text that judges an op depends on what is resident. T3 judges each op in every text that shows it.

**Recommended: C.** It has B's gain where people and agents work, and where sync delivers branches that nobody reads it costs at most one load and one copy more than today, not `k`. A is the fallback if the contract behind C1 turns out not to hold for views.

**An unread `All`** keeps today's drawback: proposal ops are concurrent to `MAIN`'s and end the critical versions that let the kernel drop its walker. A text of `MAIN` alone has more of them. I expect cheaper judgments there. [U]

**Later rules versions.** With adoption (D96), a receipt makes older ops visible on `MAIN`. `shows` then depends on the receipts in the prefix, and `advance` must apply newly shown ops when it meets one. C2 and C5 must be proved again in that spec. [U]

## After a refused trial: drop

**As today.** The kernel cannot undo an apply. A clone before each trial would be the second copy again, and P2d allows 0 B for it. New is that the view goes with the judging text, so the next use replays the log once.

**How often** [I]: a command of one op never drops, except at a hold. A command of several drops if the signer fails after the first, or a later op is refused, held or parked; its planner makes valid ops, so the signer and capacity remain. A signed entry drops if it ends `rejected` or `waiting` after an apply. No product path sends signed entries yet.

**Counted** [O]: on each of P5's two smokes, 205 settlements reached `finish_settlement` with an applied op, and `discard_trial` was never called. The counter stood before `commit()` and did not see D7's drops, so it says nothing about failed commits or holds. For the full load I did not count. Its driver fails on any refusal but `BaseConflict` (`p5/load/commands.rs:220`), which comes before any apply. [I]

## `prepare` and `preview`

- **An edit** borrows its text and clones nothing (`command/edit/mod.rs:69`). A stale edit reads the older version from the current text (`diff_since`, D93) and loads no other. [O]
- **The slot** of a text that `prepare` loads belongs to the writer's frame in `settle_command`. The cut only borrows it, since the cut ends with `prepare`. After `prepare` the slot is the trial's working text of its key (D1), at `n₀`, with no apply. So a cold edit loads once. Today it loads twice, for `prepare` and for the judge.
- **The budget rule for kept loads** (`2-p5.md`, "A command keeps the current view it had to load") falls away for texts: the loaded text is the trial's own. Whether it stays resident is decided when it goes back, by the budget. For trees the rule stays.
- **Undo and redo previews stay as they are** [O]: a warm preview clones the text, applies the op and compares the runs (`command/control.rs:233–258`); a cold one loads a private text and changes it. The private text is dropped, and the trial loads again. Keeping an unchanged copy for the trial would hold every document of a large undo until the signature.
- **The trial cannot answer the preview.** r1 thought so, and the review refuted it. Documents `X < Y`; one author and intent `I` inserted `x` in `X` and `y` in `Y`; a signed `DeleteY` is parked on `Ux`, the undo's op in `X`. The preview says that both documents change. In the trial `Ux` wakes `DeleteY`, and then `Uy` changes nothing. The receipt must say what the preview says. This history becomes a test of the control commands (T4).

## After the commit

One order, on the writer thread. A **hand-over** takes place if the commit has a `CommitInfo`; it **succeeds** if it passes step 5. Steps 2 to 4 can meet an error, step 5 can find a stop, and step 6 cannot fail.

1. `commit()` returns `Ok`. From here the commit stands, whatever happens.
2. The store brings the texts up: D5, on every write entry; and D9, if there is a hand-over. It reads one snapshot of the committed state.
3. The store lends `deve-core` the `CommitInfo`, the joined runs of each branch that reports, and its live text. `deve-core` first **keeps** the trees that `prepare` loaded, then updates trees, viewers (characters and authors come from the lent texts), P6's steps, versions and heads. "Keep, then update" is signed (`2-p5.md`, "A command keeps…").
4. `deve-core` builds every event of the commit and publishes none.
5. **The check.** The store reads the shared stop once. If it is not set, the hand-over has succeeded.
6. The store puts the texts back and evicts to its budget, and `deve-core` publishes all events. Nothing here can fail, and the stop is not read again.

Without a `CommitInfo` there is no hand-over: steps 3 and 4 and the events fall away, and `deve-core` keeps the loaded trees when the call returns. Steps 2, 5 and the return of the texts remain.

**Step 5 orders the commit against a concurrent reader's stop** (second review, B3). A reader may find a damaged row while step 4 finishes, and no call here returns an error. A stop before the check: both caches are emptied and no event is published. A stop after it: it comes later in the order, the commit's events were due, and the next call answers `StoreStopped`. There is no check for each subscriber, so a commit's events are published all or not at all. Today's checks after `commit()` stand before `deve-core`'s update and do not cover it. **Step 5 replaces every one of them** [O]:

| Exit | Today |
|---|---|
| command | `command.rs:259` |
| signed entry | `settlement.rs:292`, before the texts go back; `settlement.rs:121`, once more before `settle_entry_with_commit` returns |
| every delivery, a raise at open included | `mod.rs:688`, before the texts go back |
| delivery slice | `mod.rs:551`, once more before it returns |
| all of them | `finish_write` and `write_exit` (`mod.rs:581–593`) |

After step 5 none of them may turn the answer into `StoreStopped`. `write_exit` may still empty the cache: that is absence, and the next call finds the stop.

**The outcomes are P5's four,** with the first one taken apart. It changes for texts:

| Outcome | What happens |
|---|---|
| **Gap** in the commit numbers, or a generation other than the one `deve-core` holds | `deve-core`'s derived state is cleared and the event is a reset, as today. Live texts stay after a gap: D5 has moved them on every write entry, whether or not `deve-core` heard of it. After a rebuild there are none, by its own rule |
| **The old delivery position is gone** (evicted, or an abbreviated row), and an entry is absent | a tree that must be loaded at the old position cannot be: clear and reset, as today. A text needs no old position, only `n₀`, so it no longer causes a reset; if all is resident, today there is none either |
| **LRU eviction** | absence. The text loads when it is needed; a viewer keeps its own state |
| **Corruption** found in steps 2 to 4 | the shared stop is set, the store's cache and `deve-core`'s are emptied, this call answers `StoreCorrupt`, later ones `StoreStopped`. The commit and its receipt stand; no event of the commit is published, not even of entries already updated |
| **Storage error** in steps 2 to 4 | the same, with the error's own class |
| **A stop** found at step 5 | the same; this call answers as today when it finds one after a commit: `StoreStopped` from a command, from the delivery slice and from a signed entry through `settle_entry_with_commit` |
| **Success** | all events are published |

**A step may be left out only if the cache has no room for it.** Its bytes are counted by looking up each run in the text, and the one error there is `StoreCorrupt("stream run")` (`stream.rs:266`). That is corruption, and has its outcome above. P6's design note lets the commit go on instead, which P2d's stop rule forbids; it needs that one change. Where an event turns runs into characters, `expect` (`events.rs:228`) becomes the same error.

**Three positions stay apart:** a document's `seq`, a branch's exact R heads, and the delivery position with its generation. `next_seq` proves nothing about the heads.

**A text is lent only with its heads** (second review, B4). The store reads the exact R heads of the branch from `heads`, in the snapshot of the lend, a proposal's merged with `MAIN`'s as today. If they are not the frontier of the events the text has applied, the answer is `StoreCorrupt`. Otherwise the text and its heads are lent together, and `deve-core` uses these heads.

- **On a sound store they are equal.** `heads` drops the direct parents of each admitted op and adds the op (`engine.rs:599`), and so does the kernel's frontier (`egwalker.rs:1578`). In the view of `b`, the maximal ops are the heads of `b` and those **heads of `MAIN`** that no head of `b` covers; that is the merge (`command_cut.rs:624`). If `b` has no op, they are `MAIN`'s heads. [O, I]
- **Then the text belongs to the version.** `deve-core` calls a version current if it contains these heads (`cache.rs:570`). Then it contains all ops the text holds, and the text holds all ops of the branch. [I]
- **Cost:** no more reads where the current heads are read in the same snapshot anyway, as in each document read and each update today. A stream that serves a kept step reads no heads today (`live_cut(at, &[])`, `stream.rs:434`); if it borrows the live text for the characters, the check adds that read. It has to be counted on its own. [I] The kernel has the frontier in memory.
- `All` is never lent and needs no check. This applies to every lend, in `prepare`, in a read and in step 3.

A commit that touches only the tree changes no text. If its ops are visible on `b`, it can change the version of a document on `b`, and the delta is empty. A tree op of another proposal changes nothing on `b`. [I]

**A read that finds no live text** asks the store, which loads it from the last committed state and lends it under the same check. It then goes into the LRU, if it fits; otherwise the caller gets it as its own and drops it, as at budget 0. A read at an older version stays `deve-core`'s: a fixed view under `view_budget`.

**Streams that fell behind** rebuild an older position and replay one commit (`stream.rs:518–568`). For them `Reader::update_text` stays, with its checks of position and admission. Only its use in `Views::update` (`cache.rs:783`) goes. The independent `Reader` and `ReadView` never touch the live texts, as signed.

## On a damaged store

C1 to C3 hold on a sound store only. A view has fewer candidates than the union, so it asks the R index less. If the reach row of a proposal's op `p` is missing, an `Undo` on `MAIN` that matches `p`'s intent stops today's store at that row; a text of `MAIN` never asks and answers `EmptyUndo`, which is the sound store's answer.

A missing row in `heads` is another case, and there `next_seq` would not help. `MAIN` creates the document with `t`, then `i` inserts `a`, and the row of `i` is lost. Today's read answers version `{t}` with an empty text. A text loaded by `seq` alone would answer `{t}` with `a`, which nobody could rebuild. With the check above the answer is `StoreCorrupt`.

The rule meant here is D78's (`2-p5.md`, l. 988): every answer is the sound store's, today's on the same damaged store, or a storage error, never a third. **For the whole answer of a read or an event it does not hold. This is open.**

### Open: R3-B1, the version beside the text

The check proves that the text fits its branch's heads. It proves nothing about the version of the whole scope, which `version.rs` makes from the tree's heads and the document's. All ops below are on `MAIN`: `t` creates document `d`; `u` creates a folder, after `t`; `i` inserts `a` and needs `t`; `j` inserts `b` after `i`. `u` and `j` are concurrent, so the sound tip of `d` is `{u, j}`.

**First history, a read.** The rows `heads(Tree, MAIN, u)` and `reach_L_op(i)` are lost. `d`'s text is not in memory, and the tip is read.

| | Version | Text |
|---|---|---|
| sound store | `{u, j}` | `ab` |
| today, same damage | `StoreCorrupt("reach_L_op")` | |
| this design, same damage | `{j}` | `ab` |

Today's load asks the L index about every row and meets the lost one by chance. A load by `seq` does not ask. [O for the code, I for the outcome]

**Second history, an event** (`Engine::subscribe`, `testkit` only). `j` is not there yet. Only `heads(Tree, MAIN, u)` is lost. `MAIN`'s tree is in memory, `d`'s text is not, and `d` is subscribed. `j` is committed with an abbreviated delivery row, so the old position is gone. Today the absent text needs it, and the event is a reset. Here the text needs only `n₀`: the event is an ordinary delta with version `{j}`. On the sound store its version is `{u, j}`. [I]

**What is not new.** With only the tree's row lost, today's read already answers `{j}` with `ab`. With the text in memory, today answers so in the first history too, and publishes the delta with `{j}` in the second: a hit asks for neither the L row nor the old position (`cache.rs:605`, `cache.rs:720`). [I] So this design does not make the wrong version. It loses a second detection that today depends on what is in memory.

**Two ways out,** for the owner (point 7):

- **(a) Narrow the promise to what D78 says, each changed call site:** given the heads and the version it gets as input, the text or the runs are the sound store's, today's or an error. The version of the scope stays as right or wrong as today. T6 then compares per call site, and the two histories stand in it as known cases.
- **(b) Keep it for the whole answer,** with a proof of its own for the version, and an error where it cannot be given. Asking the L index about every row, as today, would answer the first history on a cold load, but neither a hit nor the second one. A proof for the tree's heads, like the text's, looks sufficient for both histories. That is a new rule, so it is only [noted](../research/2026-12-24-one-replica/README.md), not designed. [U]

**In both cases** any missing or undecodable row that is read stops the handle, and no such error is swallowed. Damage that stays in range cannot be seen without re-validation (S1 §9), and nothing is promised for it.

## Ownership and budgets

- **The `Store` owns the live texts,** their LRU and `replica_budget`. They change inside its transactions, and only it knows how each one ends. `deve-core` borrows them. Two kinds of private text remain in `deve-core`, and neither is a second authority. A preview's ends with the call. A stream that fell behind keeps one across pages, at its own older position, until it reaches kept steps; it is never read as the current text, and never judges.
- **`deve-core` owns what it derives,** under `view_budget`: viewers, fixed views, streams' cuts and steps, trees of other branches. Outside every budget are P6's marks, as in its design, and `MAIN`'s tree, as signed.
- **Charge:** a live text once, by D106's heap charge, which contains its totals. It is charged again whenever it goes back, also after a refused apply. The runs of a commit are transient, as today.
- **Age:** a lend and a judgment renew it, D5 does not.
- **Peaks** beside the residents: the working texts of one transaction, one private text of a preview, and the texts D9 loads. No text is evicted while it is taken or lent (D1, one thread).
- **At budget 0** nothing is resident between calls.
- **Figures** (D109, by the charge, not measured here): D40's hot set needs 54 to 61 MiB once, against 108 to 122 after step 1. The candidates now are 96 MiB for `replica_budget` (D103) and 80 MiB for `view_budget` (D109). Here the texts leave the second, so I propose 80 MiB for `replica_budget`, and P6 counts what `view_budget` needs once its step 1 is built. D104's gate is unchanged: 512,000,000 bytes without swap, `VmHWM` at most 400,000,000 in run A.

**Not recommended:** one LRU across both crates (two owners of one number), or a view budget that is what the texts leave over (steps would vanish when documents grow).

## The tree: later

The argument holds for the tree's verdicts, and it has no capacity. The gain is one tree: 11.9 MB at 10⁴ nodes, 1.09 GB at 10⁶ (`2-p5.md`). But a drop is a replay of the whole tree log, a proposal branch that writes needs a second whole tree, and changes come from comparing nodes, not from a sink. J would apply as it is. A later item, after the texts have run.

## What it amends

| Text | Now | Becomes |
|---|---|---|
| `2-s1.md` §9 and C30 (l. 606) | the trusted entry takes "committed, admitted logs only" | also rows of the **same write transaction** that have passed every stage and are written to `dag_log` and all indexes. A text that holds such a row is dropped if they do not commit. Network frames, imports and pending ops keep the normal path |
| `2-p2d.md`, A3 "warm"; `2-p5.md`, P5-7 `a3` | on a hot hit "trusted replay is also 0 and no `dag_log` row of the document is read" | counted for each text, over the whole attempt, a restored trial included; rows scanned, fed and judged apart. **History:** rows below `n₀`. A text taken from the cache scans and feeds none. **Suffix:** rows from `n₀` on. Each is judged or fed at most once in a text. A text made by D9 counts as one cold load |
| `2-p5.md`, `a3`'s pinned counts and hit counters | cold: judge, command and read each replay | judge and command share one replay; derived again, with the reason there. Two hit counts stay: a judgment on a resident text, and a lend of one. **The stale case** (a skipped publication) no longer makes a text stale: it must show 0 text loads, and the forced stale load moves to a branch's live tree. A fixed view never goes stale; its test stays one of exact reuse, and of a miss after a clear |
| `2-p2d.md`, Ownership | every branch in one replica, "never serves a view" | live texts by key, lent as views; `All` never is |
| `2-p2d.md`, Invariant H | a hot replica equals a cold load; `hot`'s order is by committed transactions | O in place of the first clause, W beside it; the order is by last use, lends included. The clauses on the tree, holds, retained bytes and the budget stay |
| `2-p2d.md`, "Hot judging replicas" (l. 179, 180, 203, 484) | a held document's replica is always dropped; an unchanged one returns after an abort | the text that judged the held op is dropped, the document's others stay, and D9 may load its branch again; D3 and D4 for the rest |
| `2-p5.md`, step 7 of the settlement (l. 189) | after `commit()`: retained bytes, publish to `hot`, return the info | the order of "After the commit": the texts are lent first and put back after the check |
| `2-p5.md`, view wrappers (l. 245) and `architecture.md` §5 | a view is the closure of its Frontier, then the branch filter; an entry is used only with its exact heads; any gap makes entries load cold | for a live text, the log in `seq` order with the branch filter, and the frontier check at each lend; a gap does not concern it. Older versions stay closure first |
| `2-p5.md`, l. 584–592, the cache-wide position and its tests | a gap, a new generation or an evicted position clears every entry | derived entries only. `views_delivery_eviction_drops_entries` is the case with only the text absent, since `Views::new` loads `MAIN`'s tree (`cache.rs:222`) [O]; its answer would change from a reset to a delta [I]. With that tree absent too, the reset stays |
| `2-p5.md`, D78's "Rows always read" (l. 989) | a view load reads each member's state and reach row | a live text's load does not read them for membership; the kernel's questions still do. Whether the rule of three answers stays for the whole answer is open (R3-B1) |
| `2-p2d.md`, post-commit observation | `store-metrics` only, refuses other branches | the product's reports; `ObservationBranch` and the observed entries go |
| `2-p2d.md`, "Store reads stay cold and never fill or touch `hot`" | every read | `ReadView`, `text` and `Reader` still; the new lend fills and renews |
| `2-p2d.md`, contract of `apply_reporting_checked` | fills a vector, empty on refusal and error | writes a sink, and nothing to it on refusal or error; its equivalence tests stay |
| `2-p5.md`, l. 14, "The view cache", owner item 9 | `deve-core`'s LRU holds texts | the texts are the store's; the cache holds derived state and trees. Condition V stays, and the outcomes as in the table above |
| `2-p5.md`, "A command keeps the current view it had to load" | two slots, a joint fit before the trial | for texts, the slot above, also after a builder's defect; for trees unchanged |
| `2-p2a.md` §8 | a document's replica holds every branch | only the key `All` |
| `2-s1.md` §8, with `2-p5.md` owner item 5 (c) | who keeps replicas per branch: P2's, then `deve-core`'s | the store's. Its rule "a replica that serves a view holds only that view" stays |
| `2-s1.md` §8 (l. 426) | an LRU of documents | of `(document, key)`; texts of one document are evicted apart |
| D103 (1), D109 (3) | candidates: 96 MiB for `replica_budget` (D103), 80 MiB for `view_budget` (D109, in place of D103's 96) | 80 MiB for `replica_budget`; `view_budget` from P6's count; owner point 5 |
| D86 (4) | two copies until a proof | superseded for texts, stands for the tree |
| D79 | a module "copies it or asks for it, and never keeps a second writable copy" | the text can stay: `deve-core` asks. D86 (4) and D109 call it amended; owner point 3 |
| `architecture.md` §5 | `deve-core` owns the view cache | it owns derived views; live texts are the ledger's |

**Public surface.** `deve-ledger`: lend a live text (from the store and from `CommandCut`), the hand-over of step 3, the sets that must and may report. `TextView` stays the borrowed type. `deve-crdt`: `apply_reporting_checked` takes a `ChangeSink`, and `EgWalkerText::applied_frontier` leaves `testkit` (it reads a field that every build maintains, `egwalker.rs:606`); no new type. Both need a D-number.

**Unchanged:** the op format, stored bytes, the crate direction and dependencies, the interface of `Engine::subscribe`, and on a sound store every answer and error.

## What stays outside

- **One event graph for all versions, with a light document each.** Not blocked. It leaves one owner and one function that makes a branch's state from the log, and that is where such a split would attach. C1 and C2 would still say which version may judge.
- **History before a critical version on disk.** Not blocked. The fold stays the definition; only its representation, the reads of a load and D106's charge would change.

## Parts

After P6's step 1 is merged, since both change `cache.rs` and `stream.rs`.

1. **The kernel's checked entry with a sink** (`deve-crdt`), and T1. The `store-metrics` callers adapt; `spike2` and `p2d` as little as compiles.
2. **Live texts in the store** (`deve-ledger`): keys, J, D1 to D9, the frontier check, the `min`, the two counts. `deve-core` still uses its own views. `COEFFICIENTS` goes in a commit of its own here.
3. **`deve-core` borrows them:** the lend, the order after the commit, the reporting sets. The cache's text entries, `Loads`' text slot and the text half of `Views::update` go.
4. **Texts and budgets:** the amended documents, `a3`'s counts, `charge` and `peaks`, the candidates for run A.

**Undoing the change:** no stored byte changes, so an older build opens the same store. Part 2 alone saves nothing, so parts 2 and 3 are merged together and reverted together.

## Tests

No new matrix row (D86); no observable flow changes.

- **T1, `deve-crdt`:** the run above as a property test, with its oracle and its cuts. `OpId`s against the application order, and the review's example. After each refusal, and after an outer `LogCorrupt`: no run; after a refusal also the state unchanged, and more ops.
- **T2, `deve-ledger`, O:** P2d's full check of Invariant H (`test_check_hot`) after every step, by key; which texts are resident, their order, charges, hits and both counts, so that dropping everything cannot pass. Histories with several branches, wake-ups across branches and documents, and every row of C4's table. **Every write entry on an open handle** with texts of `MAIN`, `P` and `All` resident before it, each followed by an op that depends on the new row: `deliver`, `deliver_batch`, `deliver_queued`, the slice, a command, `settle_entry` and `settle_entry_with_commit` (both build a `CommitInfo`; the first drops it), `settle_signed_entry` (none), and the `store-metrics` entries. **A raise at open** starts with an empty cache, so it is a case of its own: `open` and `open_with_commit`, a raise that admits held ops of `MAIN` and of `P`, then the state of the texts it made and an op that depends on them. **At budget 0** nothing can be resident before or after a call: there the answers and the empty cache are checked, not reuse. The first op of a proposal after `MAIN` ops, in one delivery and in two. Budgets 0, tiny and unbounded. After a rebuild the cache must be empty, not just equal.
- **T3, `deve-ledger`, J:** under `testkit` each judgment is repeated in every text that shows the op and in a fresh union. Among them ops whose parents are on their own proposal. Holds at small limits for each of the three totals, with hidden characters and other branches counted, and one case with `V + Δ < M ≤ U + Δ < L`, made with the kernel's test bound for `M` (`has_room`), since a limit above `u32::MAX` alone would not catch a missing `min`.
- **T4, `deve-core`, W:** each report against a cold replay from `n₀`. Both histories of B1 with a viewer on `MAIN`; a text loaded in the middle of a transaction, after some of its rows; `MAIN` fan-out to several followed branches, one of them already hiding the change; an evicted delivery position, once with only the text absent (a delta) and once with a tree absent that must be loaded (a reset); commits of only the tree or of another document; a stream that falls behind, stops inside an insert and loses its steps, compared by offset, bytes, version and runs; the history of "The trial cannot answer the preview" with its receipt, events and resend.
- **T5, faults after the commit on a living handle:** an I/O error, `LogCorrupt`, a run that is not in its text, and a reader's stop in each of the steps 2 to 4, also at the second of two viewers; a reader's stop between step 4 and the check, at a barrier; and `deve-core` failing to read the tip after a rebuild. No event is published, both caches are empty, the error's class is kept, later calls answer `StoreStopped`, and the receipt is there after a reopen. A stop right after the check: this call answers its success, all events are published, and the next call answers `StoreStopped`. Both orders for every exit in the table of step 5, the signed entry included. Beside them the crash barriers.
- **T6, a damaged store:** the lost reach row and the lost text head above, each derived row that a lend or a judgment reads removed one at a time, D78's injections, and both histories of R3-B1, which need two rows and a certain cache. What it compares, the call site's answer or the whole one, follows from owner point 7. The cached and the uncached case are run apart.
- **The stream's kept step** (after P6): the reads of its lend, counted apart.

**Negative controls,** each must fail a named test:

| Control | Caught by |
|---|---|
| an op on `b` judged in a text that does not show `b` | T3, the op with a parent on its proposal |
| D2 left out | T2 (`StoreCorrupt` on valid input) |
| D4 classifies by the first refusal | T2 |
| D5 left out for one resident text | T2, T4 |
| D5 only if there is a `CommitInfo` | T2, a plain `deliver` |
| a load of `All` that finds only `MAIN` rows is called `MAIN` | T2, the first op of a proposal |
| a second working text of one key | T2 |
| no check at step 5 | T5 |
| a text lent without the frontier check | T6, the lost row of `heads` |
| characters of a control op by `OpId` | T1 (seen) |
| a text kept after a hold (D7) | T2 |
| D9 left out, or fed from `All` | T4, B1's histories |
| a load in the middle reports from its own start, not from `n₀` | T4 |
| totals of shown rows only; the `min` left out | T3 |
| runs handed on from a refused trial | T4 |
| no merge of deletes; no `join` | T1 (seen: both fail at once) |
| `keep` after the update | P5's test, and T4 |
| events published one by one | T5 |
| the cache not emptied by a rebuild | T2 |

## What is not proved

- The optimized kernel equals the definitions: a tested contract, under C1 and C5.
- C4's table and C5's steps 2 and 3 come from reading the code. T1 to T5 have to exercise them.
- **The whole answer on a damaged store: refuted by R3-B1,** open. The argument covers the heads of the lent text only, and other lost rows are not gone through.
- That the borrows compile as described, and every size and time. Nothing here is measured.

## Open points for the owner

1. **Variant C:** a text in memory that shows the op's branch judges; if there is none, one is loaded by table J: `MAIN`, the proposal's own text if it must report, or a replica of all branches. Alternatives: A or B. *Recommended: C.*
2. **The store owns the live texts,** `deve-core` borrows them. *Recommended: yes.*
3. **D79's wording.** D86 (4) and D109 say that sharing amends it. I find it satisfied: one module owns the current state, and the other asks. The one text `deve-core` keeps and moves itself is a lagging stream's, at an older position. *Recommended:* leave its text and record this reading in the decision.
4. **The trusted entry may take rows of its own write transaction** (S1 §9), and **P2d's A3 and P5's `a3` get two counts.** The alternative is to judge such rows a second time, which A3 forbids as well. *Recommended: yes, limited as in the table.*
5. **Two budgets with new meanings,** and other candidates: 80 MiB for `replica_budget` in place of D103's 96, and a smaller `view_budget` than D109's 80. Alternatives: one joint LRU, or a remainder. *Recommended: two; the values are put to you with P6's count.*
6. **Drop after a refused trial,** the view included, at the cost of one replay. *Recommended: yes.*
7. **On a damaged store, open (R3-B1):** (a) D78's rule for each changed call site, or (b) for the whole answer, with a proof of its own for the version. *Recommended: (a).* D78's sentence speaks of call sites. The wrong version comes from code that this change does not touch, and today gives it too, with one row lost or with the text in memory. What is lost is a detection by chance. (b) needs a new rule for the tree's heads; if you want that protection, it is worth having for every read, with or without this change, and so as an item of its own. The price of (a): in the first history a cold read that stops today answers with a version that lacks `u`.
8. **New public surface** in `deve-ledger`; in `deve-crdt` one changed signature, and `applied_frontier` outside `testkit`. *Recommended: yes, with a D-number when part 1 starts.*
9. **The tree later,** as its own item. *Recommended: yes.*
10. **Fewer resets.** A gap, or an evicted delivery position, no longer drops a text, and an absent text no longer turns a commit's event into a reset. Only `Engine::subscribe` (`testkit`) can see it. On a damaged store it is R3-B1's second history, so it depends on point 7. *Recommended: yes; keeping the reset would need an old position that texts have no use for.*
