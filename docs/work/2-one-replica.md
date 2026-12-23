# Phase 2: one shared text replica

- **Status: draft r2, 2026-12-24.** r1 was reviewed (Codex, `gpt-6.3-astra`, static reading) and not passed. Not signed. Nothing is built before the owner signs (D109, step 2).
- **Phase:** 2, work item P5. It follows P6's step 1, which removes the stream's replica.
- **Read at** `cb827c11d`; every line number is of that commit.
- **Marks.** **[O]** observed: read in the signed text or the code, or run. **[I]** inferred: follows from marked statements by the argument given. **[U]** unverified.

**Result.** The judging replica and the live view of a text can be one object. The `Store` owns it. An op is judged in the view of its own branch if somebody uses that view, and otherwise in a replica of all branches, which exists only then. Whatever a transaction does not commit is dropped. No stored byte and no op format changes. Two signed rules do change: the trusted entry may take rows of its own write transaction (S1 §9), and P2d's A3 counts are split accordingly.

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

**Invariant W (reports).** Let a commit move `next_seq(d)` from `n₀` to `n₁`. Every branch `b` that **must report** `d` hands over, once, the runs of exactly the rows of `[n₀, n₁)` that `b` shows, in `seq` order, as an update of `R(d, b, n₀)` reports them. A branch that **may report** does the same or hands over nothing. Without a commit nobody hands over anything.

- **Must report:** the views in `deve-core`'s `Interest`, which `Views::update` loads today if they are absent. Only `Engine::subscribe` fills it, so in the product this set is empty now. [O]
- **May report:** the views with P6's mark. If one has no report, its stream falls back to the replay.
- `All` never reports.

**The discipline:**

- **D1.** A transaction changes a live text only after it took it out of the cache, by a move.
- **D2.** Before a live text judges, it is advanced over the transaction's own rows to the current `next_seq(d)`.
- **D3.** It goes back only after `commit()` returned `Ok`.
- **D4.** If the transaction's ops are not committed, it goes back only if it had no successful apply since it was taken and its `seq` is still `n₀`. Otherwise it is dropped. A refused apply does not count, and no other op's refusal matters.
- **D5.** After a commit, every live text of `d` that was resident or taken, and is not dropped, is advanced to `n₁`.
- **D6.** An error after judgment started, and every stop, empties the cache.
- **D7.** After a capacity hold the judging text is dropped at once, with its runs.
- **D8.** A live text of a branch collects the runs of its rows in `[n₀, seq)`. A load inside or after the transaction runs to `n₀` without a sink, then on with one.
- **D9.** After a commit, a branch that must report `d` and has no live text gets one by a load from the committed rows, under D8.

**Lemma (one step).** Let `X` be in state `R(d, κ, n)` with `n = next_seq(d)`, and let `κ` show `e`. If the checked apply succeeds and `e` is admitted, `X` is then in state `R(d, κ, n+1)`.
*Proof.* `admit` writes `e` at `seq = n` and increments `next_seq` (`engine.rs:395`). `settle` judges and admits one op before it judges the next (`engine.rs:450`), so no row comes between. The checked and the trusted entry run the same `apply_event`; the checked one adds the judgment and, on a refusal, moves a kept walker back (`egwalker.rs:1434`). So both give the same state. This does not use C5. [O, I] ∎

**O holds.** By the lemma and D2, a taken text is always in state `R(d, κ, seq)` for the transaction's own log, except after an apply that no row follows. That happens only at a hold, and D7 drops it. If the transaction commits, its log is the committed one, and D5 finishes. If not, a text that D4 keeps holds no row at or above `n₀`, and the log below `n₀` never changes. [I]

**W holds.** `seq` only grows, and each row is applied and reported in the step that passes it, by the judge or by `advance`. So by D8 a live text of `b` always holds the runs of the rows of `[n₀, seq)` that `b` shows, each once. D5 takes it to `n₁`. A text that was dropped took its runs with it, and D9 makes them again from `n₀` on committed rows. By C5 they are the same runs, whoever applied the row. [I]

**A hold in a transaction that commits** (review B1): `MAIN` holds `a`; branch `P` has deleted `a`. One delivery brings `m = Delete(0,1)` on `MAIN`, admitted, then `h = Insert`, which the store's limit holds. `h` may also be parked and woken by `m`. `MAIN`'s text is dropped at `h`, but `m` is committed and must be reported. D9 loads `MAIN` at `n₀` and advances it over `m`. `All` could not serve: there `a` is already hidden by `P`, so `m` changes nothing. No second hold can follow, as a held document is not judged again.

**The ends** [O for today's code, I for what is kept]:

| End | Live texts | Reports | Code today |
|---|---|---|---|
| Commit with admitted ops, no hold | kept, D5 | W | `command.rs:260`, `settlement.rs:293`, `mod.rs:689` |
| The same, with a hold | the judge is dropped (D7), the others kept, D5, D9 | W | `engine.rs:346–355` |
| Commit of a delivery that admits no op of the document (parked, refused, held) | kept, unchanged; at a hold the judge is dropped | none | `mod.rs:688` |
| The trial is refused or `waiting`; its ops are restored and a record of the request is committed | D4 for each text, over the whole trial: a first op refused and a second one applied drops it | none | `command.rs:223–260`, `settlement.rs:258–295` |
| Commit without an admission (alias, already achieved, a refusal before the trial) | what `prepare` loaded is kept | none; no `CommitInfo`, no position consumed | `commits.rs:381` |
| Ended without a commit and without an error: duplicates, a known receipt, not initialized, `Unrecorded` | kept if any was loaded | none | `command.rs:177–202`, `mod.rs:683` |
| The signer fails | D4 | none | `command.rs:227` |
| A builder's defect | as `Unrecorded`, which is how the store sees it: a loaded text is unchanged and is kept. `deve-core` keeps no tree, as today | none | `command/edit/mod.rs:248`, `deve-core/engine.rs:241` |
| `StoreCorrupt`, a storage error, a failed commit | all dropped, the handle stops (D6) | none; if the commit stands, see "After the commit" | `mod.rs:588` |
| A reader stops the handle, during a write or between two | nothing is lent from then on; the cache is emptied at the next write's exit or at close | none | `stop.rs`, `mod.rs:581` |
| A rebuild that commits | all dropped: they were judged with the old R rows | reset | `rebuild.rs:57` |
| A rebuild that fails: ordinary error before its commit | all kept, the old state stays | none | `rebuild.rs:51` |
| A rebuild that meets `StoreCorrupt`, fails in its commit, or cannot load the tree after it | all dropped, the handle stops | none | `rebuild.rs:51–70` |
| Create, open, recovery, a limit raise at open, close | the cache is empty at the start; a raise ends like a delivery | as a delivery | `lifecycle.rs:185`, `mod.rs:567` |

Write transactions that touch no text (request chunks and expiry, `meta`) change no live text. Test entries that damage a store on purpose are outside. `metrics_take_replica(doc)` takes the text under the key `MAIN` out for good, which is an eviction.

**D2 is a new duty.** An op on `MAIN` admitted earlier in the transaction is missing from a text of `b`, or from an `All` used before, until D2 brings it. Without D2 a later op with that parent meets `MissingParent`, which stops the store on valid input. [I] D2 feeds the trusted entry rows that are not committed yet. Today's rule forbids that; see "What it amends".

### C5. Reports do not depend on who applied the row

**Claim.** For a row `e` that `b` shows: the list a checked apply on `R(d, b, n)` reports equals, after `join`, the list a trusted apply reports on any replica in that state.

**Proof.**

1. **The changed characters** and their direction are given by the states before and after `e`, so by the one-step lemma they are equal. Each changes once, by the net effect of the whole op (`apply_eff_flips`, `walker.rs:1218`). [O, I]
2. **Their order** is fixed by the state too: an `Insert` is one run; a `Delete` takes its targets in document order (`walker.rs:1057`); a control op takes them by character number, which is application order (`apply_eff_flips`, `change_eff`, `walker.rs:1315`). So the list of single-character edits, positions included, is a function of the state and `e`. This is why "the same set of ops" is not enough, and `seq` order is. [O, I]
3. **What can differ** is how that list is cut into edits, since the walkers' records are cut differently. Both entries then merge deletes with the same cascade (`report`, `egwalker.rs:978`; `coalesce_deletes`, `reporting.rs:146`), and `join` (`stream.rs:238`) merges inserts. It remains that cuts do not show. [I]
   - **Inserts.** A control op's edit lies within one insert op, since only records of one op are merged (`mergeable`, `walker.rs:443`). Its pieces follow each other with adjacent offsets and positions, so `join` restores it.
   - **Deletes of a `Delete`.** Positions never go back, so two neighbours merge exactly if their positions are equal, and the pieces of one edit have equal positions. So cuts do not matter.
   - **Deletes of a control op.** Let an edit remove `c₁…c_{m+k}`, neighbours in one insert and in the visible text, whole or cut after `c_m`, and let `T` be the delete before it. By the merge rule the two forms can differ only if `T` closed the gap between `c_m` and `c_{m+1}`. Then `T`'s characters stand between two consecutive characters of one insert. In the tree of `1a-semantics.md` §2, `c_{m+1}` is the right child of `c_m`, so they descend from one of the two, and their insert saw that insert. So their numbers are larger, and a control op, which goes by number, removes them later, not before. The same excludes it at each further step of the cascade. ∎

The review's example, `Delete(1,1), Delete(0,2)` against `Delete(1,1), Delete(0,1), Delete(0,1)`, is the excluded case. The proof rests on the kernel's correctness, as C1 does, and on my reading of the walker. It wants a second reader.

**For a whole commit** the rows come in `seq` order, the order of `commit.admissions`. `join` merges neighbours only, so the joined list of a commit depends only on the joined list of each row. Change lists are therefore joined wherever they are kept. `Views::update` hands on raw lists today (`cache.rs:685`); after this change they are joined, so a text delta may be cut differently with the same content. The viewer joins by itself, and `Engine::subscribe` exists only under `testkit`. [O]

### Evidence

A scratch property test on this commit [O], not committed; part 1 brings it in as T1. It has the checked entry with the product's run sink, and an oracle that uses `ReferenceText` alone: it lists the changed characters one by one in the order of C5, step 2, and applies the merge rule to single characters.

| 1,000 random histories, 1 to 4 branches | |
|---|---|
| Ops judged, each in its own past alone, in the union, and in every view that shows it | 67,421: 47,478 admitted, 10,125 `OutOfRange`, 7,822 `EmptyUndo`, 1,996 `InvalidRevert` |
| Verdicts that differed; refusals that reported a run or changed a view's state | 0; 0 |
| Lists compared for an admitted op and a view: judge, update, cold replay, a text that judges its own branch's ops and is fed the others, and oracle | 92,424, of which 44,946 in a view of another branch than the op's; 0 differed |
| The union's list differed from the view's | 49,252 |

- **Cuts were forced:** every edit of the judge was cut into single characters before the merge, in all 92,424 lists. On their own the walkers cut 211 update lists.
- **Controls:** without the merge of deletes, and without `join`, the test fails at once.
- **Not covered:** the store, transactions, capacity, long documents. The judge and the oracle share the merge rule, since that rule is the definition of the normal form.

r1 cited 166,392 comparisons as judge against update. That was wrong: they were update against a cold replay, and the judge was compared in 85,743 of them, through the old per-character form.

## Which live text judges

- **J1.** An op on `b` is judged in the live text of `b` if it is resident, taken by the command, or must report (then it is loaded). Otherwise in any resident text that shows `b`: `All`, or for an op on `MAIN` any at all. Otherwise `All` is loaded.
- **J2.** A load of `All` that meets no row outside `MAIN` gets the key `MAIN`. So while a document has only `MAIN` ops, both are one object. A key never changes afterwards.

J1 is sound by C1 and C2. It touches neither D4 nor W: D4 asks the same of every text, and a branch's text reports for itself whatever it judges.

### The variants

- **A:** the union always judges. It is also `MAIN`'s view while the document has no op outside `MAIN`.
- **B** (r1): always the view of the op's branch. The union only as a fallback for a second load in one transaction.
- **C:** J1 and J2. The orchestrator's variant, with one addition (any text that shows the branch may judge) and one simplification (a key is fixed for life).

**Resident copies of a document's history, and loads,** each a replay of its `N` rows, with room in the budget unless stated [I]:

| Load | Today, after step 1 | A | B | C |
|---|---|---|---|---|
| Only `MAIN` ops, edited and read | 2 copies | 1 | 1 | 1 |
| An agent's proposal: it edits `b` by commands, people edit `MAIN` | 3 copies | 3 | 2 | 2 |
| The first proposal op, delivered to an unread branch while `MAIN` is resident | no load | no load; the shared object goes on as the union, and `MAIN` loads again when it is used | 1 load | 1 load |
| Then ops for `k` unread branches, one transaction each | no load, 1 copy beside `MAIN` | the same | **`k` loads, up to `k` copies** | no load, 1 copy beside `MAIN` |
| The same, in one transaction | no load | no load | 2 loads | no load |
| Budget 0: one op on `MAIN`, `f` absent branches that must report | `1 + f` loads | `1 + f` | `1 + f`, or `f` with `MAIN` among them | as B |
| A hold in that transaction | no more | no more | 1 more for the dropped text, if it must report | as B |

- **Copies.** B has at most `k + 1`. C has the branches somebody used, plus `All`, plus a `MAIN` text from before the first proposal until it ages out. D5 does not renew an age, so an `All` that no longer judges ages out like any unused text.
- **Applies.** Each admitted op is applied once in every resident text that shows it, `All` included while it is resident. Today that is the union and the views; in B there is no union.
- **Code.** B already needs the key `All` inside a transaction, with rules when to load and drop it. C makes it an ordinary entry and removes those rules. C adds J2.
- **Proof.** C1, C2, O and W are stated for a key, so C costs one word in each. A needs no C1 for branches, but needs W all the same, because the union cannot report for a branch.
- **Risk.** In C the kind of text that judges an op depends on what is resident. T3 judges each op in every text that shows it.

**Recommended: C.** It has B's gain where people and agents work, and today's cost where sync delivers branches that nobody reads. A is the fallback if the contract behind C1 turns out not to hold for views.

**An unread `All`** keeps today's drawback: proposal ops are concurrent to `MAIN`'s and end the critical versions that let the kernel drop its walker. A text of `MAIN` alone has more of them. I expect cheaper judgments there. [U]

**Later rules versions.** With adoption (D96), a receipt makes older ops visible on `MAIN`. `shows` then depends on the receipts in the prefix, and `advance` must apply newly shown ops when it meets one. C2 and C5 must be proved again in that spec. [U]

## After a refused trial: drop

**As today.** The kernel cannot undo an apply. A clone before each trial would be the second copy again, and P2d allows 0 B for it. New is that the view goes with the judging text, so the next use replays the log once.

**How often** [I]: a command of one op never drops, except at a hold. A command of several drops if the signer fails after the first, or a later op is refused, held or parked; its planner makes valid ops, so the signer and capacity remain. A signed entry drops if it ends `rejected` or `waiting` after an apply. No product path sends signed entries yet.

**Counted** [O]: on each of P5's two smokes, 205 settlements reached `finish_settlement` with an applied op, and `discard_trial` was never called. The counter stood before `commit()` and did not see D7's drops, so it says nothing about failed commits or holds. For the full load I did not count. Its driver fails on any refusal but `BaseConflict` (`p5/load/commands.rs:220`), which comes before any apply. [I]

## `prepare` and `preview`

- **An edit** borrows its text and clones nothing (`command/edit/mod.rs:69`). A stale edit reads the older version from the current text (`diff_since`, D93) and loads no other. [O]
- **The slot** of a text that `prepare` loads belongs to the writer's frame in `settle_command`. The cut only borrows it, since the cut ends with `prepare`. After `prepare` the slot becomes the trial's taken text, at `n₀`, with no apply. So a cold edit loads once. Today it loads twice, for `prepare` and for the judge.
- **The budget rule for kept loads** (`2-p5.md`, "A command keeps the current view it had to load") falls away for texts: the loaded text is the trial's own. Whether it stays resident is decided when it goes back, by the budget. For trees the rule stays.
- **Undo and redo previews stay as they are** [O]: a warm preview clones the text, applies the op and compares the runs (`command/control.rs:233–258`); a cold one loads a private text and changes it. The private text is dropped, and the trial loads again. Keeping an unchanged copy for the trial would hold every document of a large undo until the signature.
- **The trial cannot answer the preview.** r1 thought so, and the review refuted it. Documents `X < Y`; one author and intent `I` inserted `x` in `X` and `y` in `Y`; a signed `DeleteY` is parked on `Ux`, the undo's op in `X`. The preview says that both documents change. In the trial `Ux` wakes `DeleteY`, and then `Uy` changes nothing. The receipt must say what the preview says. This history becomes a test of the control commands (T4).

## After the commit

One order, on the writer thread. Steps 2 to 4 can fail, 5 and 6 cannot.

1. `commit()` returns `Ok`. From here the commit stands, whatever happens.
2. The store brings the texts up: D5, then D9, reading one snapshot of the committed state.
3. The store lends `deve-core` the `CommitInfo`, the joined runs of each branch that reports, and its live text. `deve-core` first **keeps** the trees that `prepare` loaded, then updates trees, viewers (characters and authors come from the lent texts), P6's steps, versions and heads. "Keep, then update" is signed (`2-p5.md`, "A command keeps…").
4. `deve-core` builds every event of the commit and publishes none.
5. The store puts the texts back and evicts to its budget.
6. `deve-core` publishes all events.

Without a `CommitInfo` there are no steps 2 to 4 and no 6; `deve-core` keeps the loaded trees when the call returns.

**The outcomes are P5's four.** Three are unchanged; the gap changes for texts:

| Outcome | What happens |
|---|---|
| **Gap** in `deve-core`'s position, or a new generation | its derived state is cleared and the event is a reset, as today. Live texts stay: D5 moves them by the log, without `deve-core`, so a missed `CommitInfo` cannot make one stale. Today a gap drops them too |
| **Eviction** | absence. The text loads when it is needed; a viewer keeps its own state |
| **Corruption** found in steps 2 to 4 | the shared stop is set, the store's cache and `deve-core`'s are emptied, this call answers `StoreCorrupt`, later ones `StoreStopped`. The commit and its receipt stand; no event of the commit is published, not even of entries already updated |
| **Storage error** in steps 2 to 4 | the same, with the error's own class |
| **Success** | all events are published |

A step whose bytes cannot be counted is not kept, and the commit goes on, as in P6's design.

**Three positions stay apart:** a document's `seq`, a branch's exact R heads, and the delivery position with its generation. A live text proves its version by being resident at `next_seq` of the last commit, on the only writing thread; the heads that a read returns come from `heads` in the same snapshot. A commit that touches only the tree changes a document's version but no text, and still gives an empty delta. [I]

**A read that finds no live text** asks the store, which loads it from the last committed state and lends it. It then goes into the LRU, if it fits; otherwise the caller gets it as its own and drops it, as at budget 0. A read at an older version stays `deve-core`'s: a fixed view under `view_budget`.

**Streams that fell behind** rebuild an older position and replay one commit (`stream.rs:518–568`). For them `Reader::update_text` stays, with its checks of position and admission. Only its use in `Views::update` (`cache.rs:783`) goes. The independent `Reader` and `ReadView` never touch the live texts, as signed.

## On a damaged store

C1 to C3 hold on a sound store only. A view has fewer candidates than the union, so it asks the R index less. If the reach row of a proposal's op `p` is missing, an `Undo` on `MAIN` that matches `p`'s intent stops today's store at that row; a text of `MAIN` never asks and answers `EmptyUndo`, which is the sound store's answer.

The rule is D78's (`2-p5.md`): **every answer is the sound store's, today's on the same damaged store, or a storage error, never a third.** Any missing or undecodable row that is read stops the handle, and no such error is swallowed. Damage that stays in range cannot be seen without re-validation (S1 §9), and nothing is promised for it.

## Ownership and budgets

- **The `Store` owns the live texts,** their LRU and `replica_budget`. They change inside its transactions, and only it knows how each one ends. `deve-core` borrows them. Two kinds of private text remain in `deve-core`, and neither is a second authority. A preview's ends with the call. A stream that fell behind keeps one across pages, at its own older position, until it reaches kept steps; it is never read as the current text, and never judges.
- **`deve-core` owns what it derives,** under `view_budget`: viewers, fixed views, streams' cuts and steps, trees of other branches. Outside every budget are P6's marks, as in its design, and `MAIN`'s tree, as signed.
- **Charge:** a live text once, by D106's heap charge, which contains its totals. It is charged again whenever it goes back, also after a refused apply. The runs of a commit are transient, as today.
- **Age:** a lend and a judgment renew it, D5 does not.
- **Peaks** beside the residents: the taken texts of one transaction, one private text of a preview, and the texts D9 loads. No text is evicted while it is taken or lent (D1, one thread).
- **At budget 0** nothing is resident between calls.
- **Figures** (D109, by the charge, not measured here): D40's hot set needs 54 to 61 MiB once, against 108 to 122 after step 1. D109 gave 80 MiB to `view_budget`. Here the texts leave that budget, so I propose 80 MiB for `replica_budget`, and P6 counts what `view_budget` needs once its step 1 is built. D104's gate is unchanged: 512,000,000 bytes without swap, `VmHWM` at most 400,000,000 in run A.

**Not recommended:** one LRU across both crates (two owners of one number), or a view budget that is what the texts leave over (steps would vanish when documents grow).

## The tree: later

The argument holds for the tree's verdicts, and it has no capacity. The gain is one tree: 11.9 MB at 10⁴ nodes, 1.09 GB at 10⁶ (`2-p5.md`). But a drop is a replay of the whole tree log, a proposal branch that writes needs a second whole tree, and changes come from comparing nodes, not from a sink. J1 and J2 would apply as they are. A later item, after the texts have run.

## What it amends

| Text | Now | Becomes |
|---|---|---|
| `2-s1.md` §9 and C30 (l. 606) | the trusted entry takes "committed, admitted logs only" | also rows of the **same write transaction** that have passed every stage and are written to `dag_log` and all indexes. A text that holds such a row is dropped if they do not commit. Network frames, imports and pending ops keep the normal path |
| `2-p2d.md`, A3 "warm"; `2-p5.md`, P5-7 `a3` | on a hot hit "trusted replay is also 0 and no `dag_log` row of the document is read" | two counts. **History:** rows below `n₀` read or fed; 0 on a hot hit. **Commit:** rows of `[n₀, n₁)` fed to a text that did not judge them; at most one for each row and each text that shows it, and one more where D9 makes a dropped text again. Judged rows are in neither |
| `2-p5.md`, `a3`'s pinned counts and hit counters | cold: judge, command and read each replay | judge and command share one replay; derived again, with the reason there. Two hit counts stay: a judgment on a resident text, and a lend of one. **The stale case** (a skipped publication) no longer makes a text stale: it must show 0 text loads, and its stale-load count and test move to the tree and to fixed views |
| `2-p2d.md`, Ownership | every branch in one replica, "never serves a view" | live texts by key, lent as views; `All` never is |
| `2-p2d.md`, Invariant H | a hot replica equals a cold load; `hot`'s order is by committed transactions | O in place of the first clause, W beside it; the order is by last use, lends included. The clauses on the tree, holds, retained bytes and the budget stay |
| `2-p2d.md`, post-commit observation | `store-metrics` only, refuses other branches | the product's reports; `ObservationBranch` and the observed entries go |
| `2-p2d.md`, "Store reads stay cold and never fill or touch `hot`" | every read | `ReadView`, `text` and `Reader` still; the new lend fills and renews |
| `2-p2d.md`, contract of `apply_reporting_checked` | fills a vector, empty on refusal and error | writes a sink, and nothing to it on refusal or error; its equivalence tests stay |
| `2-p5.md`, l. 14, "The view cache", owner item 9 | `deve-core`'s LRU holds texts | the texts are the store's; the cache holds derived state and trees. Condition V stays, and the four outcomes but for the gap: it no longer drops a text |
| `2-p5.md`, "A command keeps the current view it had to load" | two slots, a joint fit before the trial | for texts, the slot above, also after a builder's defect; for trees unchanged |
| `2-p2a.md` §8 | a document's replica holds every branch | only the key `All` |
| `2-s1.md` §8, with `2-p5.md` owner item 5 (c) | who keeps replicas per branch: P2's, then `deve-core`'s | the store's. Its rule "a replica that serves a view holds only that view" stays |
| D86 (4) | two copies until a proof | superseded for texts, stands for the tree |
| D79 | a module "copies it or asks for it, and never keeps a second writable copy" | the text can stay: `deve-core` asks. D86 (4) and D109 call it amended; owner point 3 |
| `architecture.md` §5 | `deve-core` owns the view cache | it owns derived views; live texts are the ledger's |

**Public surface.** `deve-ledger`: lend a live text (from the store and from `CommandCut`), the hand-over of step 3, the sets that must and may report. `TextView` stays the borrowed type. `deve-crdt`: `apply_reporting_checked` takes a `ChangeSink`; no new type. Both need a D-number.

**Unchanged:** the op format, stored bytes, the crate direction and dependencies, the interface of `Engine::subscribe`, and on a sound store every answer and error.

## What stays outside

- **One event graph for all versions, with a light document each.** Not blocked. It leaves one owner and one function that makes a branch's state from the log, and that is where such a split would attach. C1 and C2 would still say which version may judge.
- **History before a critical version on disk.** Not blocked. The fold stays the definition; only its representation, the reads of a load and D106's charge would change.

## Parts

After P6's step 1 is merged, since both change `cache.rs` and `stream.rs`.

1. **The kernel's checked entry with a sink** (`deve-crdt`), and T1. The `store-metrics` callers adapt; `spike2` and `p2d` as little as compiles.
2. **Live texts in the store** (`deve-ledger`): keys, J1, J2, D1 to D9, the `min`, the two counts. `deve-core` still uses its own views. `COEFFICIENTS` goes in a commit of its own here.
3. **`deve-core` borrows them:** the lend, the order after the commit, the reporting sets. The cache's text entries, `Loads`' text slot and the text half of `Views::update` go.
4. **Texts and budgets:** the amended documents, `a3`'s counts, `charge` and `peaks`, the candidates for run A.

**Undoing the change:** no stored byte changes, so an older build opens the same store. Part 2 alone saves nothing, so parts 2 and 3 are merged together and reverted together.

## Tests

No new matrix row (D86); no observable flow changes.

- **T1, `deve-crdt`:** the run above as a property test, with its oracle and its cuts. After each refusal: no run, the state unchanged, and more ops.
- **T2, `deve-ledger`, O:** P2d's full check of Invariant H (`test_check_hot`) after every step, by key; which texts are resident, their order, charges, hits and both counts, so that dropping everything cannot pass. Histories with several branches, wake-ups across branches and documents, and every row of C4's table. Budgets 0, tiny and unbounded. After a rebuild the cache must be empty, not just equal.
- **T3, `deve-ledger`, J1:** under `testkit` each judgment is repeated in every text that shows the op and in a fresh union. Among them ops whose parents are on their own proposal. Holds at small limits for each of the three totals, with hidden characters and other branches counted, and with a limit above `u32::MAX`.
- **T4, `deve-core`, W:** each report against a cold replay from `n₀`. Both histories of B1 with a viewer on `MAIN`; a text loaded in the middle of a transaction, after some of its rows; `MAIN` fan-out to several followed branches; commits of only the tree or of another document; a stream that falls behind, stops inside an insert and loses its steps, compared by offset, bytes, version and runs; the history of "The trial cannot answer the preview" with its receipt, events and resend.
- **T5, faults after the commit on a living handle:** an I/O error, `LogCorrupt` and a reader's stop in each of the steps 2 to 4, also at the second of two viewers. No event is published, the error's class is kept, later calls answer `StoreStopped`, and the receipt is there after a reopen. Beside them the crash barriers.
- **T6, a damaged store:** the case above and D78's injections, against the rule of three answers.

**Negative controls,** each must fail a named test:

| Control | Caught by |
|---|---|
| an op on `b` judged in a text that does not show `b` | T3, the op with a parent on its proposal |
| D2 left out | T2 (`StoreCorrupt` on valid input) |
| D4 classifies by the first refusal | T2 |
| D5 left out for one resident text | T2, T4 |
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
- That the borrows compile as described, and every size and time. Nothing here is measured.

## Open points for the owner

1. **Variant C:** the view of the op's branch judges if somebody uses it, else a replica of all branches. Alternatives: A or B. *Recommended: C.*
2. **The store owns the live texts,** `deve-core` borrows them. *Recommended: yes.*
3. **D79's wording.** D86 (4) and D109 say that sharing amends it. I find it satisfied: one module owns the current state, and the other asks. The one text `deve-core` keeps and moves itself is a lagging stream's, at an older position. *Recommended:* leave its text and record this reading in the decision.
4. **The trusted entry may take rows of its own write transaction** (S1 §9), and **P2d's A3 and P5's `a3` get two counts.** The alternative is to judge such rows a second time, which A3 forbids as well. *Recommended: yes, limited as in the table.*
5. **Two budgets with new meanings,** and D109's 80 MiB moves from `view_budget` to `replica_budget`. Alternatives: one joint LRU, or a remainder. *Recommended: two; the values are put to you with P6's count.*
6. **Drop after a refused trial,** the view included, at the cost of one replay. *Recommended: yes.*
7. **On a damaged store,** D78's rule of three answers instead of "every error unchanged". *Recommended: yes.*
8. **New public surface** in `deve-ledger` and one changed signature in `deve-crdt`. *Recommended: yes, with a D-number when part 1 starts.*
9. **The tree later,** as its own item. *Recommended: yes.*
