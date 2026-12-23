# Phase 2: one shared text replica

- **Status: draft r1, 2026-12-24.** Not reviewed, not signed. Nothing is built before the owner signs (D109, step 2).
- **Phase:** 2, work item P5. It follows P6's step 1, which removes the stream's replica.
- **Read at** `cb827c11d`; every line number is of that commit.
- **Marks.** **[O]** observed: read in the signed text or the code, or run. **[I]** inferred: follows from marked statements by the argument given. **[U]** unverified.

**Result.** The judging replica and the live view of a text can be one object. Judge each op in the view of its own branch, let the `Store` own that replica, and drop it whenever a transaction does not commit what it holds. The proof needs no new rule and no change to a stored byte or to the op format.

One idea of the task is corrected: the view of `b` is enough to judge an op on `b`, but not to count the document's capacity, and not to stay current by itself. Each replica therefore also counts the rows it does not hold, and is brought up to the log before it judges.

## The object

`L(d)` is the log of document `d`: the admitted ops at `seq` 0, 1, …, `next_seq − 1` (`dag_log`, `docs`). `visible(o, b)` means `branch(o) ∈ {MAIN, b}` (`views.rs:25`). For a branch `b` and `n ≤ next_seq`:

- `V(d, b, n)` = the ops of `L(d)` with `seq < n` that are visible on `b`;
- `R(d, b, n)` = the kernel state after applying `V(d, b, n)` in `seq` order, with the position `n` and the totals of **all** ops with `seq < n`, visible on `b` or not.

A **live text** is a value equal to `R(d, b, n)`. One function makes and moves it:

```text
advance(live, rows, sink):   for each row of L(d) from live.seq on
    count it in the totals; if visible on live.branch, apply it (trusted entry) and report to sink
    live.seq += 1
```

A cold load is `advance` from the empty state. Bringing a replica up to date is `advance` from where it stands. Judging op `e` is one checked apply, followed by the same count and `seq += 1` when `e` is admitted.

"Equal" means: the same visible text, undone set, control state, frontier, totals and `seq`, and the same reported changes, after joining, for every later op. The walker's cache and the split of its records may differ. That they do not show is C5.

## Claims

### C1. Locality

**Claim.** For every text op `e` and all finite sets `S`, `S'` of admitted ops of its document that contain `parents(e)`, are closed under own-DAG parents and do not contain `e`: the kernel gives `e` the same verdict in a replica of `S` as in one of `S'`, the error's fields included. `CapacityExceeded` is excepted.

**Proof.**

1. Let `P(e)` be the closure of `parents(e)`. `S` and `S'` are closed and contain `parents(e)`, so `P(e) ⊆ S ∩ S'`. [I]
2. Every stage 11 verdict is a function of `e` and `P(e)`:
   - `Insert` and `Delete` are interpreted at the version `text_parents`, and `OutOfRange` compares with that version's visible length (`1a-semantics.md` §2). [O]
   - `EmptyUndo` and `InvalidRevert` read candidates, covering and effect in `replay_past(e)` (`1b-undo.md` §1–3; `1b-b5.md` §A.7, stage 11). [O]
   - The state at a version depends only on its set of events (`1a-semantics.md` §1). [O]
3. `DuplicateEvent` cannot occur, as `e ∉ S, S'`. Neither can `MissingParent`. The order of the errors is fixed (`1a-semantics.md` §2). [O]
4. The optimized kernel must equal these definitions on every input (`1a-semantics.md` §2, `1b-undo.md` §3.3). That is a tested contract, not a proved one. So C1 holds for the code as far as that contract does. [I]

**Where the code does it** [O]: `EgWalkerText::prepare_event` (`egwalker.rs:1168`) reads the prepare version of `text_parents` and the candidates that pass the past test. The past test is answered from the store's R index (`IndexedReplayPast`), not from the replica. The one input taken from the whole replica is `has_room` (`egwalker/store.rs:557`), which is capacity.

**Run** [O]: a scratch property test on this commit judged each op in the union, in the view of its branch and in `P(e)` alone. 1,800 random histories, 1 to 4 branches, 121,348 judgments: 85,743 admitted, 18,268 `OutOfRange`, 13,889 `EmptyUndo`, 3,448 `InvalidRevert`. No verdict differed. It is not committed; part 1 brings it in (T1).

### C2. Closure

**Claim.** For every `d`, `b`, `n`: `V(d, b, n)` is closed under own-DAG parents, `seq` order is a causal order of it, and for every op `e` on branch `b` that passes stage 9, `parents(e) ⊆ V(d, b, next_seq)`.

**Proof.**

1. Let `p ∈ V(d, b, n)` and `q ∈ parents(p)`. Stage 7 required `q` to be admitted before `p`, so `seq(q) < seq(p) < n`. A log is a causal order (`2-s1.md` §3, "a range scan of one DAG is a causal order"). [O]
2. Stage 9 required `branch(q) ∈ {MAIN, branch(p)} ⊆ {MAIN, b}`. So `q ∈ V(d, b, n)`. This is the theorem "views are replayable", (i), of `1b-b5.md` §B.3, for a log prefix. [O]
3. The third part is steps 1 and 2 with `p = e`. [I]

**Where the code does it** [O]: `rules::before_apply` runs stage 7, then `views::check_structure` (`rules.rs:83–95`; the branch rule is `views.rs:55`), and `Engine::judge` calls it before it touches a replica. `MAIN` ops are the case `b = MAIN`: they can have only `MAIN` parents.

**Consequence of C1 and C2.** `V(d, b, next_seq)` and the union of all branches are both sets as in C1. So an op on `b` gets the same verdict in the view of `b` as in today's judging replica, capacity apart. [I]

### C3. Capacity

**Claim.** With the totals of all rows in each live text, an op is held exactly when it is held today.

**Proof.**

1. Stage 12 counts the document's events, characters and parent links on every branch, strictly below the limits. `advance` and the judging apply count every row, visible or not, so the totals at `seq = n` are those of the union at `n`. A cold load already reads and decodes every row of the log (`engine.rs:843`, `view_replica.rs:438`), so this costs no read. [O, I]
2. The store checks after the kernel (`apply_checked`, `engine.rs:663`): an invalid op is `rejected` first, as stage 11 precedes 12. This stays. [O]
3. The kernel's `has_room` counts the same three units over its own content (`egwalker/store.rs:557`), which is at most the union's. If every limit is at most `u32::MAX`, then the kernel has room whenever the store has, so the store's check decides alone. `Limits::default()` is `u32::MAX`. [O, I]
4. `Limits` are `u64` and I found no check of them against `u32::MAX`. With a larger limit, today the kernel holds at `u32::MAX` of the union; in a view it would hold later. **The store's check therefore takes `min(limit, u32::MAX)`.** This keeps today's answer. [I]

No stored format changes. `events == seq == docs.next_seq` stays the check of a load, now with the rows of other branches counted. `held` stays a flag in `docs`.

### C4. The log fold is kept through every end of a transaction

**Invariant O.** Between transactions, on a handle that is not stopped, every resident live text of `(d, b)` equals `R(d, b, next_seq(d))` of the last committed state. Absence is always allowed.

**The discipline** (today's `hot`, with the key `(d, b)`):

- D1. A transaction changes a replica only after it took it out of the cache, by a move.
- D2. Before a replica judges or is read in the transaction, it is advanced over the transaction's own rows to the current `next_seq(d)`.
- D3. A replica goes back only after `commit()` returned `Ok`.
- D4. At any other end, a replica goes back only if it holds nothing of this transaction: no apply since it was taken, and its `seq` is still `next_seq(d)` at the start. Every other one is dropped.
- D5. After a commit, every resident live text of a document with new rows is advanced to the tip before anything reads it.
- D6. An error after judgment started, and every stop, empties the cache.

**Claim.** D1 to D6 keep Invariant O at every end in the table.

**Lemma.** If `X = R(d, b, n)` with `n = next_seq(d)` and `e` is on `b` and admitted, then `X` after the judging apply is `R(d, b, n+1)`.
*Proof.* `admit` writes `e` at `seq = n` and increments `next_seq` (`engine.rs:395`). `settle` judges and admits one op before it judges the next (`engine.rs:450`), so no row comes between. The checked and the trusted entry run the same `apply_event`; the checked one adds only the judgment and, on a refusal, moves a kept walker back (`egwalker.rs:1434`). [O, I] ∎

| End | What happened to the replicas | Kept | Code today |
|---|---|---|---|
| Committed | each equals `R(d, b, m)` with `m ≤ next_seq(d)` by the lemma and D2 | yes, then D5 | `command.rs:260`, `settlement.rs:293`, `mod.rs:689` |
| Refused by the kernel, first op | the kernel's error leaves it unchanged (`1a-semantics.md` §1) | yes (D4) | `engine.rs:357` |
| Refused after some ops applied | holds rows the savepoint took back | dropped (D4) | `engine.rs:548`, `settlement.rs:298` |
| `waiting` | the same | dropped (D4) | the same |
| A hold by the kernel's or the store's limit | the store's check comes after the apply, so the kernel may hold an op that has no row | dropped at once, not at the end | `engine.rs:346–347` |
| Refused before the kernel, or answered without a record | only loaded or unchanged replicas | yes (D4) | `command.rs:215–260` |
| A delivery that changes nothing (duplicates, a refused frame) | only loaded or unchanged replicas; the transaction is dropped | yes (D4) | `engine.rs:517`, `mod.rs:683` |
| The signer fails in the middle | aborted | dropped (D4) | `command.rs:227` |
| A failed commit, any storage error, `StoreCorrupt` | unknown | all dropped (D6) | `mod.rs:588`, `mod.rs:584` |
| A stop by a reader during the transaction | a read sets the shared stop | all dropped at the write's exit; none is lent while stopped | `mod.rs:581–586` |
| A rebuild of the derived tables | `dag_log` and its `seq` stay; the replicas were judged with the old R rows, which the rebuild may have replaced because they were damaged | all dropped after its commit; an error before the commit leaves the old state and the replicas | `rebuild.rs:57` |
| Open, recovery, close | no resident replica | none | `lifecycle.rs:185`, `mod.rs:567` |
| A limit raise at open | judged like any delivery; the cache starts empty | as "committed" | `lifecycle.rs` |

"Dropped at once" matters for a hold: such a replica has an extra op but the right `seq`, so D4's comparison alone would not find it. [I]

**Wake-ups** are judged in the same loop. A woken op on another branch, or on another document, takes its own replica under D1 and D2. **D2 is a new duty.** Today the union sees every admission by itself. Here an op `m` on `MAIN`, admitted earlier in the same transaction, is missing from a replica of `b` until D2 brings it in. Without D2 a later op on `b` with parent `m` meets `MissingParent`, which the store reads as corruption and stops (`engine.rs:384–390`). It fails closed, but it would fail on valid input. [I]

### C5. The judge's changes are the view's update

**Claim.** For each row `e` visible on `b`, the joined list of runs reported by the judging apply on `R(d, b, n)` equals the joined list that a trusted apply of `e` reports on any replica with the same rows in the same order.

**Argument.**

1. By the lemma both start from the same fold. A control op's edits are ordered by application order, so "the same set of ops" would not be enough; "the same rows in `seq` order" is. [O, I]
2. Both entries call the same apply. Each character changes at most once, by the net effect of the whole op, and touched ranges come out in the order of the characters' internal numbers (`apply_eff_flips`, `walker.rs:1218`), which is application order. [O]
3. The two walkers may stand at different versions, and their records may be split in different places. A split cuts a run into adjacent pieces. `join` (`stream.rs:238`) puts them together. [I]

Step 3 is not proved for the walker's whole internal state. **Evidence** [O]: 166,392 pairs of lists in the scratch run: judge against update, and against a cold replay. All were equal after `join`. Before `join` 213 differed.

**For a whole commit,** the rows come in `seq` order, which is the order of `commit.admissions` that `update_text` walks today. `join` merges neighbours only, so joining the whole list depends only on the joined list of each row. [I] The change lists must therefore be joined wherever they are kept or compared. P6's step 1 does that. `Views::update` hands on the raw list today (`cache.rs:685`); after this change it is the joined one. **So a text delta may be split differently, with the same content.** Two readers see it: the viewer, which joins by itself, and `Engine::subscribe`, which exists only under `testkit`. [O] Neither changes its interface.

**The union's report could not serve** [O]: in 43,113 of the cases it differed from the view's.

**What replaces the path.** Today `judge` can report only under `store-metrics`, per character, and refuses a document with an op outside `MAIN` (`ObservationBranch`). Instead, `judge` gives the kernel the run-form `ChangeSink` that the trusted entry already takes. The runs live beside the working replica: they are collected only for rows of this transaction, dropped with the replica, made again if it is loaded again, and handed on only after `commit()` returned `Ok`.

## Variants

The comparison follows from the claims and from the code as read. [I]

| | **A.** Share while the document has no op outside `MAIN` | **B.** Judge each op in the view of its branch |
|---|---|---|
| Proof | trivial: the union is the view | C1 to C5 |
| Copies of a document with only `MAIN` ops | 1 | 1 |
| With `k` resident proposal branches | `k + 2` (union, `MAIN`, each branch), as today | `k + 1` |
| When the first proposal op arrives | a clone, or a replay | nothing special |
| Afterwards | the document never shares again: rules v1 has no adoption, so the op stays outside `MAIN` | shares always |
| Code | all of today's, plus the switch between two regimes | one regime; the union is only a fallback inside a transaction |

**Recommended: B.** Proposal branches are how agents write (ADR 0018), so A saves least where the product is headed. B also has one path to test instead of two and the transitions between them. A is the fallback if the review breaks C1 for the kernel.

**Later rules versions.** With adoption (D96), a receipt makes older ops visible on `MAIN`. `visible` then depends on the receipts in the prefix, and `advance` must apply newly visible ops when it meets the receipt. The study claims closure for those views too. C2 and C5 must be proved again in that spec. [U]

### B: a branch without a resident view

- **First need in a transaction:** load `V(d, b, ·)` from the transaction's rows. It is a replay, as every miss of `hot` is today. If the transaction commits, it is resident afterwards.
- **A second load of the same document in the same transaction** builds the union instead: the same type with "visible" always true. C1 covers it, as the union is closed. It judges every further op of that document whose branch has no replica in the transaction, and is dropped at the end. So a transaction replays a document at most twice, whatever number of branches it touches; today it is once. Without this rule a batch of 256 frames on 256 branches would replay it 256 times.
- **A new document** starts from the empty state in every view: no replay.
- **Late or delivered ops, imports:** the rules above, with D2 between ops of different branches. An op on `b` changes no other branch's view except its `seq` and totals. An op on `MAIN` is applied in each resident view of the document, once each, as `Views::update` does today.

`MAIN`'s kernel no longer holds proposal ops. They are concurrent to `MAIN`'s, and end the critical versions that let the kernel drop its walker. I expect cheaper judgment on `MAIN` in documents with proposals. [U]

## After a refused trial: drop

**Recommended: drop, as today.** [I] The kernel has no way back from an apply. The alternatives are a clone before the first apply of a trial, which is the second copy again at the peak, or an inverse of the walker, which is a new part of the kernel with its own proof.

The cost is new in one respect: the view goes with the judging replica, so the next read or write of the document replays its log once. Today the view survives.

**How often** [I, from the code]:

- A command of one op never drops, except by a capacity hold: a refused op changed nothing.
- A command of several ops drops if the signer fails after the first, or if a later op is refused, held or parked. The planner makes valid ops with parents it has read, so with one writer thread only the signer and capacity remain.
- A signed entry drops if it is `rejected` or `waiting` after one of its frames applied. No product path sends signed entries yet; a CLI's journal does later.

**Counted** [O], in a test build of this commit with a counter in `finish_settlement` and `discard_trial`, on P5's two smokes: 205 of 205 commands ended committed in `nv1`, and 205 of 205 in `keystroke`; none discarded a trial with an applied op. For the full load I did not count. The driver fails the run on any refusal but `BaseConflict` (`p5/load/commands.rs:220–226`), which comes from `prepare`, before any op applies. So a full run that passes has no drop either. [I]

## `prepare` and `preview`

- **An edit clones nothing today** [O]: the planner borrows the view (`command/edit/mod.rs:69`), and the plan it returns holds ops, not the borrow. The `for<'cut>` bound of `prepare` (`command.rs:134`) keeps any borrow of the cut from outliving it. So the replica can be lent through the cut during `prepare` and moved into the trial afterwards; the compiler checks it.
- **A command that finds no view** loads it once, for `prepare` and the judge. Today it is loaded twice, once by `deve-core` and once by the store (`cache.rs:321`, `engine.rs:843`). [O] The slot that keeps it moves from `cache::Loads` into the cut. By D4 it stays resident even if the command is refused before the trial.
- **A stale base** needs the text at the base, a third version. It stays a private load of the command.
- **Undo and redo previews clone the whole live view** [O] (`command/control.rs:233–245`; the tree at 183), apply the op to the clone, and compare the visible runs before and after. **The clone stays in this change.** It is a peak of one replica for one command, as today.
- **Later, optional (part 5):** the preview asks whether the op would change anything. The trial's report answers that: for a control op, no reported run means the same visible characters. By C5, step 2, each character changes once, by its net effect. In 15,629 admitted control ops no case broke either direction. [O] The clone could go, but the receipt's detail would be decided after the trial, not in `prepare`. That changes the shape of `Prepared`.

## Ownership and budgets

This section is design; statements about today are read in the code. [O]

- **The `Store` owns the live texts,** their LRU and `replica_budget`. They change inside its transactions, and only it knows how each one ends. `deve-core` gets `&LiveText`, never a copy it could write. I read this as D79's rule, not an exception to it: today two modules hold writable replicas made from one log, afterwards one does. D86 (4) and D109 call it an amendment (owner point 3).
- **`deve-core` keeps what it derives:** viewers (the rope and its runs), views at fixed versions, streams' steps and cuts, trees of other branches, and P6's marks. They stay under `view_budget`.
- **The hand-over after a commit.** The store lends the commit's joined runs and each touched live text to one callback of `deve-core`, after `commit()` returned `Ok` and before it puts the replicas back and evicts. The callback resolves authors and characters, updates viewers and records steps. So no eviction can come between a commit and its events, also at budget 0.
- **Followed views.** A viewer no longer sits on its text: it stays valid when the text is evicted or dropped, and is moved by the next commit's runs. Today a watched branch whose view is absent is loaded during `Views::update`. `deve-core` passes the store the set of `(d, b)` that must report. For those the store loads the view at the start `seq` and advances it with a sink. This replaces the merge of heads with `covers_r` for texts, since a position in the log is simpler than a frontier there. D109's marks do not load, as in P6's step 1.
- **Eviction in the middle of a command:** none. A replica in use is out of the LRU (D1) or borrowed from it, and one thread does both (`2-p5.md`, P5-5: `Engine` on one writer thread). [O]
- **Reads renew the age** of a live text. So Invariant H's "order of last use by a committed transaction" becomes "order of last use".
- **What is charged where:** a live text once, to `replica_budget`, by D106's charge plus the constant of the totals. Fixed views, viewers and steps to `view_budget`, as now.
- **Figures** (D109, counted by the charge, not measured here): D40's hot set needs 54 to 61 MiB in one budget, against 108 to 122 after step 1. Candidates for run A: `replica_budget` 80 MiB, by D109's margin. For `view_budget` I have no count: it holds viewers and steps only, and P6 can count them. The product's `replica_budget` is 0 today, so without a value every command replays its document.
- **At budget 0** nothing is resident between calls. A command still loads only once.

**Not recommended:** one LRU across both crates (two owners of one number), or a view budget that is what the texts leave over (a stream's steps would vanish when documents grow).

## The tree: later

The same argument holds for the tree's verdicts. Stage 11 uses `replay_past` there too, B5's theorem covers the tree, and it has no capacity. [O, I] The gain is one tree: 11.9 MB at 10⁴ nodes, 1.09 GB at 10⁶ (`2-p5.md`). Three things differ:

- one tree serves the whole repository, so D4's "drop" is a replay of the whole tree log. The store already does it after a trial that touched the tree, but `MAIN`'s view survives it today;
- judging in `b`'s view needs a second whole tree for each proposal branch that writes;
- its changes come from comparing nodes, not from a sink.

Recommended: a later item, after the texts have run. Variant A fits the tree better: share while no tree op is outside `MAIN`. Nothing here blocks it.

## What it amends

| Text | Now | Becomes |
|---|---|---|
| `2-p2d.md`, "Hot judging replicas", Ownership | every branch in one replica; "never serves a view" | one live text per `(document, branch)`, lent as the view |
| `2-p2d.md`, Invariant H | equals a cold load; order of last use by a committed transaction | Invariant O; order of last use, reads included |
| `2-p2d.md`, post-commit observation | `store-metrics` only, refuses other branches | the product path's runs; `ObservationBranch` goes |
| `2-p5.md`, line 14 and "The view cache" | `hot` never serves a view; `deve-core`'s LRU holds texts | texts are the store's; the cache holds derived state and trees |
| `2-p5.md`, condition V | a readable entry equals a trusted cold replay | the same, for the lent text by Invariant O |
| `2-p5.md`, owner item 9 | one total split between judging and views | one budget for live texts, one for derived state |
| `2-p5.md`, "A command keeps the current view it had to load" | two slots in `cache::Loads` | the text's slot is the store's |
| `2-p2a.md` §8 | a document's replica holds every branch | only as the fallback in a transaction |
| `2-s1.md` §8 (D56) | per-branch view replicas are `deve-core`'s | texts are the store's. Its rule "a replica that serves a view holds only that view" stays |
| D79 | "another module copies it or asks for it, and never keeps a second writable copy" | its wording can stay, I think: `deve-core` asks. D86 (4) and D109 say it is amended; owner point 3 |
| D86 (4) | two copies until a proof | superseded for texts, stands for the tree |
| `architecture.md` §5 | `deve-core` owns the view cache | it owns derived views; live texts are the ledger's |
| D103, D109 | two candidates | one for live texts, one for derived state |

**Public surface.** `deve-ledger`: lend a live text (from the store and from `CommandCut`), the callback after a commit, the followed set. `TextView` stays the borrowed type. `Reader::update_text` leaves. `deve-crdt`: `apply_reporting_checked` takes a `ChangeSink` instead of a vector. No new type there. Both need a D-number, as D93 did.

**Unchanged:** the op format, stored bytes, the crate direction, `deve-core`'s dependencies, the interface of `Engine::subscribe`, every answer and error of the product. Under `testkit` a subscriber's text delta may be split differently (C5).

## What stays outside

- **One event graph for all versions, with a light document each.** This splits the kernel into a graph of ops and a state per version. B does not block it. It leaves one owner and one place where a branch's state is made from the log (`advance`), and that is where such a split would attach. If it came, `V(d, b, ·)` would become a cursor over the shared graph, and C1 and C2 would still say why a cursor may judge.
- **History before a critical version on disk.** A replica would hold only the ops after such a version, and read older ones on demand. B does not block it and helps a little, since `MAIN`'s view has critical versions that a union with open proposals has not. It would change what a load reads and D106's charge. C4 is untouched: the fold stays the definition, and only its representation would change.

## Parts

After P6's step 1 is merged, since both change `cache.rs` and `stream.rs`.

1. **The kernel's checked entry with a sink** (`deve-crdt`), and T1. The `store-metrics` callers adapt; `spike2` and `p2d` as little as compiles.
2. **The live text in the store** (`deve-ledger`): `advance`, the key `(d, b)`, D1 to D6, the union fallback, `min(limit, u32::MAX)`, the runs beside the working replica. `deve-core` still uses its own views. `COEFFICIENTS` goes in a commit of its own here.
3. **`deve-core` borrows it:** lend, callback, followed set. The text entries of the cache, `Loads`' text slot and the text half of `Views::update` go, and with them `Reader::update_text`.
4. **Texts and budgets:** the amended documents, `charge` and `peaks` of the bench, candidates for run A.
5. **Optional:** the preview without a clone.

**Code that goes away:** the resident union, live text entries in `cache.rs`, the prior heads merge for texts, the second decode of each admission in `update_text`, `AdmittedChanges`, `ObservationBranch` and the observed entries. I expect fewer lines after part 3 than now. [U]

**Undoing the change:** no stored byte changes, so an older build opens the same store. Parts 3 and 2 are reverted in that order. After part 2 alone the memory is no better than today, so parts 2 and 3 should be merged together.

## Tests

No new matrix row (D86); no observable flow changes.

- **T1, `deve-crdt`:** the scratch run as a property test: verdicts in the union, the view and `P(e)`; joined runs of judge, update and cold replay.
- **T2, `deve-ledger`:** after every transaction of random histories, each resident live text equals a cold load (Invariant O), and every answer equals the reference store's. The histories have several branches, wake-ups across branches, holds and all ends of C4's table. Budgets 0, tiny and unbounded.
- **T3:** under `testkit`, every judgment is repeated in a union replica, and the verdicts must agree, holds included, also at small limits.
- **T4, `deve-core`:** the present differential suites of condition V, and events and steps compared with a cold replay's.
- **T5:** the crash suite's barriers around the commit and the hand-over.

**Negative controls,** each must fail a named test:

| Control | Caught by |
|---|---|
| an op on `b` judged in `MAIN`'s view | T3 |
| D2 skipped after an op on `MAIN` | T2 (`StoreCorrupt` on valid input) |
| D4 keeps an applied replica after a refused trial | T2 |
| a replica kept after a store-limit hold | T2 |
| D5 skipped for one resident branch | T2, T4 |
| totals of visible rows only | T3 at small limits |
| the `min` with `u32::MAX` left out | a unit test of the check |
| runs handed on from a refused trial | T4 |
| runs compared or stored without `join` | T1 (seen: the scratch run without `join` fails at once) |
| the cache not emptied by a rebuild | T2: a replica taken before the rebuild is still resident after it |

## What is not proved

- The optimized kernel equals the definitions (C1, step 4) and its walker state does not show (C5, step 3): tested contracts.
- Nothing here is measured. The MiB are D109's counts.
- C4's table comes from reading the code. T2 and T5 have to exercise each row.

## Open points for the owner

1. **Variant B,** each op judged in the view of its branch. Alternative: A. *Recommended: B.*
2. **The store owns the live texts,** `deve-core` borrows them. This amends the signed texts in the table above. *Recommended: yes.*
3. **D79's wording.** D86 (4) and D109 say that sharing amends it. I find it is satisfied: one module owns the state, the other asks for it. *Recommended:* leave D79's text and record this reading in the decision; amending it is the alternative.
4. **Two budgets with new meanings:** `replica_budget` for live texts, `view_budget` for derived state. Alternatives: one joint LRU, or a remainder. *Recommended: two; candidate 80 MiB for the texts, and P6 counts the other.*
5. **Drop after a refused trial,** the view included, at the cost of one replay. Alternative: a clone for each trial of several ops. *Recommended: drop.*
6. **New public surface** in `deve-ledger` and one changed signature in `deve-crdt`. *Recommended: yes, with a D-number when part 1 starts.*
7. **The tree later,** as its own item. *Recommended: yes.*
8. **The preview's clone stays** for now; part 5 is optional. *Recommended: decide after part 3.*
