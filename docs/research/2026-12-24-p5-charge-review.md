# Review of the text replica's charge

> Historical record. For current scope and status see [work/2-p5.md](../work/2-p5.md).

- **What was reviewed:** the change of D106 at `cbe999f42`: `heap_bytes` in `deve-crdt`, its use in `deve-ledger`, and the text in `docs/work/2-p5.md` and `2-p6-9.md`.
- **Reviewer:** Codex (`gpt-6.3-astra`, max), read-only. The author was Claude, so this is the cross-model review that was owed.
- **Asked for:** an allocation nobody counts, a sum of the LRU that drifts, a state reused after a rollback, or a claim in the text that an input refutes.
- **Result:** the main claim holds: none of the first three was found. Five blockers, four should-fixes and three notes. It built and ran nothing, and had neither `deve-core` nor the bench.
- The author checked each finding against the source, and ran the numbers. **All are real.** One is wider than reported (N3).

| # | Finding | Answer |
|---|---|---|
| B1 | A `debug_assert!` in `Chunked::heap` walks every chunk, in a method that promises constant time. | `push` checks the one chunk it has filled. `Chunked::check` walks them all, for every array, in `check_invariants` and in the test of the list. |
| B2 | "At most 1.46 times" is false: an empty clone is charged 484 bytes for 76, an empty replica 592 for 184. | Measured, the same. 1.46 is now the most among the samples that count it. |
| B3 | "102 to 167 MB for 10⁶ one-character ops" is not a range over all inputs. | It is the range of four inputs counted for D106. The review's two, built and dropped: 171,863,768 bytes for pairs before a kept character, and 298,315,168 for a line whose last op forks from the first (the review gave lower bounds, 171 and 229 MB). All six are described below. |
| B4 | "The memory is the same for the same replicas" is false. | The text names what changed: a clone's last chunk, a counter in each sequence, and the boxes in `Hot`. |
| B5 | `COEFFICIENTS` is still public in `deve-ledger`; D106 says it goes. | It is gone. `spike2-calibrate` keeps the four numbers for P2d's record, `h4` takes its budget from the charge of the replica it means, and a receipt names no coefficients. |
| S1 | The cache's index never shrinks. | 3,211,272 bytes stay after 32,768 documents came and went. It stands beside the budget, at its high-water mark. |
| S2 | Without `store-metrics` the judging replica's check was an empty function, and the test passed. | Its tests are a module that exists only with that feature, and the file says so. |
| S3 | A write before the check could hide an empty cache. | The write is gone. The ops go through the product slice, as when the write was there, and after each the replica is resident. So it hid nothing. |
| S4 | The test's 25% and 1,000 bytes are no bound for other inputs. | Said in the test and in `2-p5.md`: it is for nine shapes with one author. For any input the bound is each map's own error. |
| N1, N2 | The view cache's own sum; ropes and snapshots. | P6 part 9's. |
| N3 | The covers of repeated undos are quadratic and nothing limits them. | Confirmed, and worse in the tree. Below. |

**Checked after the fixes:** 396 cases of the charge against the freed heap with `store-metrics`, 1.000 to 1.124, as before; 270 of them do not need it. **Controls:** chunks of one element too many fail four tests. With the assertion in `push` taken out they fail three: one by `check` on a list, one by `check_invariants` on a replica of 8,194 events, one by the exact sum.

**Gates,** run before this paragraph and the control on the replica were added (the kernel's text tests ran again after it): fmt, both clippies of the workspace and one with the measurement features, 1,996 workspace tests, the bench's 145, the heavy suites in release (`deve-crdt` 359, `deve-ledger` 815) and the matrix `check` pass, on macOS. `deve-core`'s heavy suite ran later on `f2b5890dd`: 383 passed. `p2d-h4` ran once to its end, 60 trials; its times are not kept.

**Two changes that lose something.** `spike2-calibrate` compared the store's charge of a warm and a cold replica; its `store_charge` is P2d's formula now, so it compares their counts. The charge itself is held against the heap in `text_charge.rs`. A new receipt has no coefficients where P2d's has four.

### The second review

Codex (`gpt-6.3-astra`, max), read-only, on these fixes at `f2b5890dd`. The charge holds: exact, and in constant time, through growth, clones and cuts, and no caller is left on the old formula. One blocker, a sentence of N3 below, is corrected: the work of a replay is more than quadratic. There is no further round. In the tests:

- **The judging test delivered on another path than the one it replaced.** It uses the product slice now, and asserts after each op that the replica is resident.
- **A kept view that nobody updated passed.** The kept views are compared with the loaded one, character by character. The total that a cache of views keeps is P6 part 9's.
- **Nobody looked at a batch's answers.** Their number and each admission are asserted, and the same for each single op.
- **The upper error of the hash map was held on another entry type,** of 32 bytes. The replica's own map, with entries of 24, is held to 23 bytes too.
- **`Chunked::check` had no list to refuse.** It has one. Not added: a count of the chunks that a charge reads. It would guard the speed of debug builds only.

**Controls,** each fails: a product slice that publishes no replica, an `update_text` that does nothing and answers `true`, a batch that answers nothing, 32 bytes more for the map of intents, a `Chunked::check` that accepts everything.

**Gates,** run before this paragraph was added: fmt, both clippies of the workspace and one with the measurement features, the heavy suites in release (`deve-crdt` 360, `deve-ledger` 815) and the matrix `check` pass, on macOS. The charge is still 1.000 to 1.124 in 396 cases.

### The six inputs of B3

Each has 10⁶ `Insert`s of one `x` by one author, applied one by one to an empty `EgWalkerText`. Op `i` counts from 0, and its only parent is op `i − 1`, but for the last op of the fork. The bytes are `heap_bytes`; the charge adds the size of the value. Built again for this record, with the same results.

| Input | Position of op `i` | Intent of op `i` | Bytes |
|---|---|---|---:|
| Appends, 50 an intent | `i` | `⌊i / 50⌋` | 101,587,584 |
| Scattered, 50 an intent | `i × 0x9E3779B1 mod (i + 1)` | `⌊i / 50⌋` | 115,067,960 |
| Appends | `i` | its own | 153,197,184 |
| Scattered | `i × 0x9E3779B1 mod (i + 1)` | its own | 166,677,560 |
| Pairs before a kept character | `i − 1` for odd `i`, `i − 2` for even `i`; 0 for the first and the last op | its own | 171,863,768 |
| A line whose last op forks | `i`; the last op at 0, with op 0 as its parent | its own | 298,315,168 |

With one intent for all ops the last input has 245,886,468 bytes.

## N3: what repeated undos cost

`n` ops of one intent, then `m` undos of it, each on top of the one before. All of it is valid. Counted by the allocator through `deve-core`'s engine, in release, with the shadow oracle off:

| | Frames | Resident after | Peak of one more write after a new open | Resident after a new open |
|---|---|---|---|---|
| Text, 2,000 × 2,000, both budgets 0 | 1.3 MB | 3 MB | **18 MB** | 0.3 MB |
| the same, both budgets 96 MiB | 1.3 MB | 19 MB, charged | 18 MB | 0.3 MB |
| Tree, 1,000 × 1,000 | 0.7 MB | **172 MB** | | **174 MB** |
| Tree, 2,000 × 2,000 | 1.3 MB | **664 MB** | | **668 MB**, after 4 s |

- **The tree is the first problem.** A pair of a move and an undo of it costs about 170 bytes, half in each of the two `MAIN` trees that a host keeps, the judge's and the view's: 32 in the undo's list, the rest in the set of undos of each move. Both trees are outside every budget, nothing evicts them, and each start builds them again. **So 1.3 MB of legal ops, in two requests, need more memory than the server has (D104), and need it again at each start.** By scaling, 512 MB is reached near 1,750 × 1,750. No host was run in a container to see it stop.
- **Text** costs 4 bytes for each index that a list stores, one for each pair, in chunks of 4,096: beyond the first chunk the lists grow by 16 KB at a time. The charge counts them, so such a replica does not stay beyond its budget. But no budget is asked while one is built, and a write to a document that is not resident builds it. 12,000 × 12,000 is 576 MB (scaled).
- **Nothing on the way stops it.** `undo.intent` on an intent that is already undone commits, with "nothing visible changed": 1,000 such commands ran on a document, 500 on the tree. Signed entries pass too. The ledger's limits count ops, characters and parent links.
- **Only an `Undo` does this.** A `Revert` names its targets in its own body, so its list is no longer than its request.

### On disk and in a replay

- **The rows are linear.** No row holds a cover. The file has 4.5 MB for 2,000 ops and 8.9 MB for 4,000, the same for text and tree.
- **The pairs and the questions are quadratic, and the work of the tree is more.** Beside its question, each pair costs the tree a lookup of the move in an ordered map and a fresh insertion of the undo into the ordered set of that move. For `n` moves and `n` undos that is `n² log n`. In a line of ops the text kernel answers from its critical prefix and asks nothing. One old branch that nobody merged takes that prefix away: one more write to the 2,000 × 2,000 document then asked the index 4,000,000 questions and took 7.5 s, against 0.05 s without the branch. The tree asks for each pair at each start (read, not counted there; 2,000 questions counted for one more undo).
- By scaling the pairs alone, 12,000 × 12,000 would take minutes for each write to that text, and for each start with that tree. A repair of the memory alone does not change this.

## N3: the proposal

Accepted by the owner as D114. Both parts are built: "N3: the tree, built" and "N3: the text, built" below. This section is as it was decided.

Three forms were compared: a short list with a pass, ends on chains, and **a cover known by its size**, which an independent Codex study (`gpt-6.3-astra`, max) proposed. The third is recommended, with two changes to it: the order in the tree, and what stands behind it when the sizes differ.

### The form

- The counts stay as they are in text. In the tree the set of undos of each move becomes their number. `undone()` and `control()` then compute the lists: tests, the reference ledger and the bench call them, no path of the product.
- A cover of at most K ops is stored as today: K = 64 in text, 8 in the tree.
- **A longer cover C stores two things: its newest op `x`, and its length.** Let B be the ops of the intent up to `x`. C is a subset of B. So if B has as many ops as C, then C = B, and B can be read from the list that the kernel keeps anyway.
- **"Newest" and "up to" need an order.** In text it is the order of arrival, which `intent_prev` follows: after |C| steps down from `x` the list must be at its end. No op ever enters B later. In the tree it is (Lamport number, ID), and `by_intent` is kept in that order instead of by ID. A move that is newer than the last one goes to the end after one comparison; any other is placed by a binary search, with one lookup of a Lamport number for each step. Then what is stored is a function of the graph, and `==` holds. A late concurrent move that sorts before `x` makes the sizes differ, and they never become equal again.
- **If the sizes differ,** one pass goes from the undo's parents down to `low` and finds the cover again. It must have the stored length, or the replica is broken.
- **A new undo asks about the newest undo of its intent first.** If that one is in its past, so is all it covers, and only the other ops are asked about. If it is the only parent, nothing is asked for it.
- **A load of the tree counts once, at its end:** the controls backwards, and the complete covers of one intent together in one sweep of its list.

The study compared C with all ops of the intent in the tree. That fails as soon as the intent goes on after the undo: in 97 of 98 long covers of the row "edits go on" below, where the order gives 0.

**Unchanged:** op v1, the rows, every result, the public surface of `deve-crdt`. **Changed in the tree:** its invariants 1 and 3, and the order in which an undo asks its questions.

### Does it hold

It was not refuted. The argument above needs only that C is a subset of B, which the choice of `x` gives. A model of both kernels was held against the definition: 14,000 random histories of 30 events, each in two orders of arrival, for K = 0, 1 and 2, with forks, deletes and nested `Revert`s. It compared every cover again after each arrival, the live version, the prepare version from each admissible base (1.7 million for each K), the tree's load, and the tree's state between the two orders. Three faults put in on purpose fail: no test of the size, a size that is off by one, and taking over a cover without the question.

### What it costs

Counted on models with 400 ops and 400 undos of one intent (of ten in the second row), without a critical prefix. *Today* is also the number of entries that today's lists store, but for the rows that say otherwise. *Ends* is the text's form with K = 64, *size* the tree's with K = 8.

| History | Today: questions | Ends: questions | Size: stored | Size: questions | Size: long covers that need the pass |
|---|---:|---:|---:|---:|---:|
| one line, also beside an old branch | 160,000 | 399 | 400 | 399 | 0 |
| ten intents in turn | 16,000 | 790 | 400 | 790 | 0 |
| undo, revert, undo again | 80,000 | 199 | 200 | 598 | 0 |
| forked and merged 200 times | 160,000 | 799 | 400 | 398 | 0 |
| 400 ops side by side, then undos in a line | 160,000 | 1,590 | 400 | 0 | 0 |
| edits go on, an undo after each 4 | 20,200 | – | 110 | 399 | 0 |
| one line, another event between any two | 160,000 | 799 | 400 | 799 | 0 |
| 20 edits on one read, one undo, 20 times | 400 | 1,400 | 20 | 0 | 0 |
| 400 undos, all forked from one op | 160,000 | **0** | 400 | 159,999 | 0 |
| two branches, never merged | 160,000 (80,000 stored) | **1,199** | 400 | 160,397 | 400 |
| eight branches in turn | 160,000 (20,000 stored) | **6,014** | 400 | 160,391 | 400 |
| two branches, undos with parents `(aᵢ, bₙ₋ᵢ)` | 320,000 (160,400 stored) | **11,845** | 400 | 319,599 | 399 |

"Edits go on" was not run for ends. In text the ten intents and the eight branches have covers of 40 and 50 ops, which stay short lists: 16,000 and 20,000 entries, and no pass.

- **Memory.** At most 256 bytes for an undo, for every history. Added: the newest undo of each intent, 4 bytes in text and one optional ID in the tree. A long cover in text is one index, since the event's record has the length already.
- **Work of an undo that is turned on or off:** one step for each covered op, as today. With the pass it is one step for each parent edge above `low`, plus the moves of the intent up to the newest covered one. (Corrected on 2026-12-25: this said "for each event". `k` ops that each name the `k` below them have `k²` edges.)
- **Work of a load of the tree:** 800 steps in place of 160,000 for the line. For two branches 80,400, and 240,000 visits of the pass.
- **Code, estimated, product only:** 130 lines in text and 170 in the tree. The first form with its second step was put at 440, ends at 550.
- **The ledger's charge of the tree changes** in all three: it counts 144 bytes for each question of an undo answered with yes.
- **One answer of the index now stands for many.** A wrong yes about the earlier undo gives a wrong cover, and later undos can take it over. Today a wrong yes adds one op. It lasts until the replica is built again. Rows that are no longer asked for are no longer found missing by a load.

### How often the pass is needed

Only when an undo of **more than K ops** misses an op of its intent that came before the last one it covers, and then only when its list is read again: a `Revert` turns it off or on, the text crosses it or rebuilds a state that holds it, or the tree is loaded. By design the undo's own arrival does not need it, since its questions have just been answered.

- **Several edits on one stale base, then an undo: never.** The undo covers all of them. 100 edits on one read are one complete cover.
- **An undo from an old base: not on one line.** `undo.intent` covers what its base saw, so later edits stay. They came after `x`. A read gives the branch's heads, and what they hold is a prefix of the order of arrival. 100 edits, 50 more and an undo from the version after 100 need no pass; a comparison with the whole intent would.
- **One intent on two lines at once, undone from one of them: yes,** beyond 64 ops in a text. Two agents that share an author and an intent, and each go on from the `next_base` of their own edits, can do this (read, not run). So can an intent that is used on `MAIN` and in a proposal of the same document, in the proposal's replica. In the tree it takes 9 moves, and commands use the tree's current heads, so only a proposal or another host's entries get there.

### The pass or the index

| | The pass | The reachability index |
|---|---|---|
| Size | one function in each kernel; the tree has its own (`past_from`) | a source of answers about **any** admitted undo, handed down through `move_to`, `rebuild` and `diff_since` |
| Interface | none | `IndexedReplayPast` answers for the current op only. `TextView::diff_since` holds no transaction, and it moves the walker. So the public surface of `deve-ledger` changes |
| Failure | reads the replica's own parents and has nothing to look up; a length that differs is an error, and an equal one proves nothing after a wrong answer | a read of the store can fail while a version is half moved, and a stale read can fail too; the length checks the result as well |
| Cost | every parent edge down to `low`, and B | one question for each op in B, at most 1.9 µs (a whole write of 7.5 s asked 4,000,000) |
| A3 | needs a reading | as signed |

**The pass is smaller and fails more safely.** A3's hard fail names "any op visited by an exact past walk on an admitted op, on any path", and the pass is such a walk. Its cost can be high: 100 edits spread over 10⁶ events with a hole among them take 10⁶ steps each time the text crosses the undo, where today it is 100. A third choice needs no decision: store the whole list, as today, when the sizes differ. Then the rows with branches keep their square in memory. In the tree a list would have to be written when a late move makes a complete cover incomplete; that was not modelled.

### Alternatives considered

- **Sharing** the storage of covers: linear for a line, still a square for the last row.
- **A short list and the pass** (the first proposal). Correct, but the pass costs the span and not the cover, for ordinary histories too: 100 edits in a line over 10⁶ events are 10⁶ steps for one crossing, against 100. An event can cross an undo each time it arrives from the other side; two branches in turn did so 1,999 times in 2,000 events (counted). And its second step never fires on the line it was made for: undo `j` has `n` candidates, and the pass at least `n + j − 1` steps. So 12,000 × 12,000 would still ask 144 million questions.
- **Ends on chains** (the second proposal). Correct on its models, and the only form that asks few questions for forked histories. But a replacement is a delete and an insert side by side, so 33 replacements on one read already make more than 64 chains. An ordinary op has to ask the index for its link, and a wrong answer lasts. The counters change their meaning, and text and tree need different links.
- **A bit for each pair:** 32 times less than text today, 18 MB for 12,000 × 12,000, still a square.
- **The command refuses an undo that changes nothing:** signed entries still bring them, and it changes a signed answer.

### The tests it needs

Both kernels against the reference interpreters, on random histories with undos of undone intents, their `Revert`s, stale bases, forks and late concurrent moves, with K at 0, 1 and its value. The number of stored entries and of visits of the pass as assertions. A failed op, and going on after it. `heap_bytes` and the tree's charge against the allocator.

A cross-model review before it lands, with two questions among its own: the tree's order when moves arrive late, and a cover taken over from the newest undo, also when an answer of the index is wrong.

### Left

- **Forked histories still ask for each pair.** At up to 1.9 µs a question, two branches or undos forked from one op at 12,000 × 12,000 take up to 4.5 minutes for each start with such a tree (scaled). Nothing here bounds a start against the CLI's 30 s.
- **Nested `Revert`s with branches in turn make a replay a high power of the number of events,** today and in every form (derived by the study, not run). Before the server takes ops from others, a bound on the work of a load has to be decided and measured.

### For the owner

1. **The form:** a cover known by its size, first in the tree and then in text. Recommended.
2. **When the sizes differ:** the pass, with the reading of A3 that a kernel which finds a stored undo's cover again in its own graph does not re-validate. Recommended. The index needs no reading, but an interface. The whole list needs neither, but it was not modelled for the tree, and it leaves the memory open to a hostile writer.
3. **A bound on the work of a load,** a limit on covered pairs among the choices: undecided. It waits for a start at 12,000 × 12,000 on the built form, in a line and forked, in the container (D68). It has to be settled before the server takes ops from others. Against a limit: an op over it holds its whole target, and the tree is one target.

### Not checked

- No Rust was written. Sizes in lines and bytes are estimates. Times at 12,000 × 12,000 are scaled.
- The models have no proposal branches; that an intent on `MAIN` and in a proposal needs the pass is read from the code.
- That a replacement makes two ops side by side is read from the code and its tests. 33 of them were not run.
- The study is independent of this record's author. The changes made to its form here (the order in the tree, the question about the newest undo) had no independent review.
- The programs that gave the numbers are not committed.

## N3: the tree, built (2026-12-24, D114)

The form above, in `crates/deve-crdt/src/tree/moveop/cover.rs` and `moveop.rs`. No change of op v1, the rows, a result or the public surface.

The case that started this, counted as at the top (release, shadow oracle off, natively):

| Tree, 2,000 × 2,000 | Before | Now |
|---|---:|---:|
| Resident after a new open | 668 MB | 10.5 MB |
| The open | 4 s | 25 ms |
| Questions of one more undo after it | 2,000 | 0 |

The same with one old branch beside it. Not run: forked undos, and 12,000 × 12,000.

**Where it differs from the text above, or says more:**

- **The number of undos of a move** lies in its record in `events`, 8 bytes. The map of undone moves is gone.
- **A cover that needs the pass is not taken over.** An undo that finds the newest undo of its intent in its past, with a long cover that is no longer complete, asks about each move. So an undo's own arrival never makes a pass.
- **The pass is `past_from`,** which `apply` uses, with a source of its own in the counters: `stored_cover_steps`, beside `past_walk_steps` and not in it. The ledger's A3 counters record it for loads and for judgments. The reading of A3 is in `docs/work/2.md`, "The A3 counters, defined exactly", and in `2-p2c.md`.
- **A length that does not hold** ends the event, or the load, as `LogCorrupt`. `undone()` and `control()` do not check it; no path of the product calls them on a tree.
- **The ledger's charge** no longer counts covers. Its figures now follow from the layout: `docs/work/2-p5.md`, "The tree's own charge".
- **A wrong answer of the index** about an earlier undo is a limit of this form, accepted in D121: nothing here has to notice it, until D119's block checksums make it an error.
- **Size:** 375 lines in the new file, a quarter of them comments, and about 40 more in `moveop.rs`. The estimate was 170 lines of code.

**Tests:**

- `long_covers_equal_definitional_replay` (`tests/tree_moveop.rs`): 24 histories of 70 steps in two orders, for lists of at most 0, 1 and 8 moves. After every event, `apply`, `apply_checked`, `apply_admitted` and a load agree with each other and with the definitional oracle. No entry walks to validate, and only a `Revert` or the end of a load makes a pass.
- `cover/tests.rs`: what is stored and asked, and the visits of the pass, by shape; the edge at 8 and 9 moves; a late move inside a cover; a failed answer, after which the replica is as before and goes on; one wrong answer, or two in a row, for every question of 40 histories. A wrong answer gives an error or a wrong cover, never a panic.
- The questions of every history of the exhaustive and random suites, against a second computation of what has to be asked.
- `hot_a1_repeated_undos_of_one_intent` (`deve-ledger`): the A3 gate through a store, with the pass in its own counter.
- `tests/tree_charge.rs`: four more shapes of repeated undos, both bounds.

**Controls,** each a source mutant, caught, then restored and compared. In the kernel, 18: no test of the size; the size off by one; a cover taken over without the question; the intent's moves in ID order; the newest undo by arrival; the pass ends one level too high; an incomplete cover taken over as if complete; no check of the length; no guard on the undo's Lamport number; none on the move's; the count without its check; reverted undos counted by a load; the sweep not added up; incomplete covers left out by a load; the undone bit read after the change; the pass counted as a validation; a list of 9; a list with spare room. Two were not caught at first, the unchecked count and the list of 9. The tests with two wrong answers and with 8 and 9 moves were written for them. In the ledger, 6: the load counted before its end; the pass counted as a validation; an undo charged too little, or for its cover; no inner nodes for many parents; a move charged 500. A move charged 600 was not caught, and was called no fault. It is one: the proof needs 675.2. The generated histories of the second review below catch it.

**Gates,** on macOS: fmt, both clippies of the workspace and two with the measurement features, 2,130 workspace tests, the bench's 157, the heavy suites in release (`deve-crdt` 365, `deve-ledger` 816 with `store-metrics`, without `measure_p0_position_zero`) and the matrix `check`. `deve-core`'s heavy suite was not run.

### The Codex review of the tree (2026-12-25)

Of `c142cb35f`, by `gpt-6.3-astra`, read-only; it ran nothing. It confirms the core: with right answers the cover is the same set, also for late moves, forks and redo. It names four blockers beside it, one point to verify and two should-fixes. All seven are real.

| # | Finding | Answer |
|---|---|---|
| B1 | A count of 32 bits overflows on 2³² undos of one move, where the sets did not | `usize` in all three places, and 8 bytes more for each event. `undo_counts_have_no_32_bit_limit` starts the count high, live and in a load |
| B2 | A wrong "yes" about an earlier undo is not always found by a later checked call | The sentence is gone, and the review's case is a test: `apply_checked_tree_wrong_inherited_cover`. No question for each inherited move comes back (D121). It is a limit until D119's checksums |
| B3 | The work of a pass was given in events, and it copied every move of the intent | The bound is parent edges plus the moves up to the newest covered one, and O(log n) of all moves to find that one (corrected by the second review). `a_pass_costs_edges_and_the_moves_up_to_the_newest` pins both cases |
| B4 | The empty view is charged and frees nothing | Named as an exception, and tested. The second review replaces the exceptions by one bound |
| V | An order of arrival in which the charge may be too low | Run: 0.956 of what is freed. The figures now follow from the layout, for every order, and the case is a shape of the test: 1.022 |
| S1 | A load that fails at its end loses the counts of its passes | `finish_counted`, only with `testkit`, gives them on both outcomes. The time of the end now counts as materialization. `hot_a1_a_failed_load_reports_its_passes` makes the wrong row in a store |
| S2 | The late transition is not asserted by name, and the tests take 8 from the constant | `a_late_move_then_cancelled_and_in_force_again`, with the late move at every place. 8 and 9 are numbers, and a product build does not compile with another limit |

**Found on the way:** moves without parents that are all undone were already charged more than twice their heap, 2.48. The old shapes had none. It is named now.

**Controls,** 11, restored and compared; 10 caught: the pass filters every move of the intent; a product build that lists every cover (it does not compile); a list of 9 and of 7; a count of 32 bits; no check of the length; an incomplete cover read as a prefix; the counts of a failed load taken before its end, in the kernel and in the ledger; an undo charged 750. A target of a `Revert` charged 80 was not caught, and was called no fault. That was wrong: see finding 6 of the second review. One catch was also luck: the test counted the allocations of the whole process, those of the test runner among them. It now counts its own thread.

**Gates,** on macOS, on a machine that ran two other full gates: fmt, both clippies of the workspace and two with the measurement features, 2,136 workspace tests, the bench's 157, and the heavy suites in release (`deve-crdt` 369, `deve-ledger` 817 with `store-metrics`, without `measure_p0_position_zero`, the last 12 of them in a second run after a time limit). `deve-core`'s heavy suite was not run. **The matrix `check` is still to be repeated:** its one run ended with one failure, `ipc_next_base_registration_bound` (396 passed, 65 reused a recorded pass, 35 not tested), whose test waits 10 s for a frame and timed out. The test passed in the workspace run. Alone it failed 5 of 5 times, at a load of 55 to 65, the last two with Low Power Mode seen on. Then `main` (`9cb72b8e1`) and this tree took turns, 19 pairs at a load from 85 down to 18, with Low Power Mode off from the end of the fifth on: 19 and 18 passed, and in the last 14 pairs, all passed, a run took 7.4 s and 7.3 s of processor time. So the change does not slow the test; the deadline stays.

### The second Codex review of the tree (2026-12-25)

Of `251aa0030`, by `gpt-6.3-astra`, read-only; it ran nothing. It finds no counterexample to the cover, when the index answers right, and closes B1, B4, V, S1 and S2. It names six blockers and one should-fix. All seven are real; 3 and 6 were seen to fail under the old code or figure.

| # | Finding | Answer |
|---|---|---|
| 1 | The argument beside the limit is false for one wrong answer about a **move** of a long cover: it can surface later, or never | Corrected in `cover.rs`, `apply_checked.rs` and `2-p2d.md`. `apply_checked_tree_wrong_member_of_a_long_cover` holds both cases: nine stored and eight found, and a move wrongly left out that nothing notices. D121's limit stays |
| 2 | The search for the newest covered move reads later moves too | The bound is O((P + E + b + log n) log n), and at most O(log n) later moves are read. The test counts the timestamps read, so a linear search from the end fails |
| 3 | A clone that grows is charged too little: its log is full and doubles from its length | The charge follows the log's capacity, and a clone starts at the number of moves. Tested at each size around a doubling. The lists of intents and of reverts have no such effect |
| 4 | More trees than the three named ones are charged over twice their heap | One bound for every production tree, `2,340 + 3 × heap`, proved from full nodes, in place of the exceptions. The review's case is a shape: 9,268 for 4,432 |
| 5 | The lemma is false for an empty map, which keeps its leaf | Stated for N ≥ 1. The map is charged for every move there was, which covers the leaf. `tree_charge_covers_an_emptied_map` |
| 6 | 80 in place of 96 for a target is a fault | The claim is withdrawn. `tree_charge_counts_the_lists_of_reverts` catches it: 129 reverts of 256 undos |
| S | The high counts need 64 bits, and the sums at the ends of covers were not run with them | Gated, and the sweep over the ends is a function of its own, run with ends past 2³² |

**Generated histories.** At `d073b3b55`, `tree_charge_bounds_generated_histories` checked a cold prefix and each subsequent step of 2,000 histories, with clones and four orders of IDs. The events inside the prefix had no individual checks. The test failed on the formula before finding 3, on a move charged 600 and on a `Revert` charged 400. It did not catch an `Undo` charged 750 in place of 800, which the shapes do.

**Controls,** 23, restored and compared, all caught: the 11 of the first review, and 12 new ones: a linear search from the end; the sweep in 32 bits, and not added up; a clone charged as its source; the log's doubling left out; a move charged 600, and 1,000 (against the upper bound); a name counted once; the first `Undo` not charged; the empty tree charged 1,000; a `Revert` charged 400; no inner nodes for parents.

**Gates,** on macOS: fmt, both clippies of the workspace and three of single crates with their features, and the tests of the changed crates and of `deve-core`, which reads the charge: `deve-crdt` 366, `deve-ledger` 804 with `store-metrics`, `deve-core` 382. **Still to run,** when the machine is free: the workspace tests, the heavy suites of `deve-crdt` and `deve-ledger`, and the matrix `check`.

### Tree charge follow-up (2026-12-25)

Codex reviewed the tree at `d073b3b55` and reproduced the findings on `cbdba9394`, where both kernels share the test switch in `listed.rs`. The production tree uses `K = 8`. The [proof](../work/2-p5.md#the-trees-own-charge-2026-12-22) covers `1 ≤ K ≤ 8` on the pinned 64-bit build. The tests still allow every limit for differential replay.

- **Empty maps.** Create one node and undo it. Dropping the incrementally updated view freed 6,273 bytes, and dropping the cold load freed 5,289. Their difference is exactly the 984-byte leaf retained after removal. Both clones freed 4,641 bytes. The 648 bytes saved over a cold load are three spare slots each in the log and intent list. Only the log changes the charge, by 552 bytes.
- **Every transition.** Adding a count of individual checks to the old test failed on one creation with prefix length one. It checked zero transitions. The new test begins empty, checks each step, loads the chosen prefix independently, compares placements and continues from that cold view. It also checks every clone and compares each running count against the bytes actually freed.
- **Test limits.** The same tree can cost more than its charge when tests change the representation. Each row compares drops with the same event IDs, using allocator request sizes on the test thread.

| History | Charge (B) | Drop at K = 8 (B) | Test override | Drop with override (B) |
|---|---:|---:|---:|---:|
| 64 moves of one intent, 64 undos in a line | 158,812 | 96,942 | 64 | 221,870 |
| 2,850 creations with separate intents, one undo each, one revert of all | 7,353,424 | 7,172,196 | 0 | 7,354,596 |

At 64 each cover replaces a 96-byte box with 2,048 bytes of IDs. At zero each singleton replaces one 32-byte ID with a 96-byte box. The second case uses chosen kernel IDs that split both inner nodes and leaves to keep the maps sparse. At K = 1 its drop matches K = 8. Neither test changes the production charge or the replay oracle.

**Targeted verification on macOS arm64 with Rust 1.97.0.** `cargo test --locked --release -p deve-ledger --features store --test tree_charge` passed five tests on `cbdba9394`. Before correcting the claims, four checks failed as expected on the retained leaf in a clone, the skipped transition and the two test limits. With this follow-up seven tests passed, including 2,000 generated histories. `cargo fmt --all --check` and `cargo clippy --locked -p deve-ledger --features store --test tree_charge -- -D warnings` passed. The ignored 100,000-op suite, workspace tests and matrix were outside this run.

## N3: the text, built (2026-12-25, D114)

In `crates/deve-crdt/src/text/egwalker/cover.rs` and `store.rs`. Op v1, the rows, replay results and the product API stay unchanged. The checks following the static review are recorded in [P5](../work/2-p5.md#text-undo-after-the-static-review-2026-12-25).

**Where it differs from the decided text, or says more:**

- **A long cover keeps both ends,** its oldest op as well as its newest, 8 bytes in place of 4. The pass can then stop at the oldest covered op. `low`, where the decided text ends it, is a bound on *characters*: a cover with one delete of old text has the `low` of that text, and each pass would go down to it. The owner approved the extra four bytes on 2026-12-25.
- **What is stored says which form it is:** two entries for a cover of more than two ops are its ends. No flag, and the length was in the record already.
- **The newest undo of each intent** is 4 bytes in the row that names its newest op: 28 bytes a bucket in place of 24.
- **A stored Undo turned on or off** reads its cover again. An incomplete long cover needs a pass for each such read, including in the effect version, in the prepare version and when moving between versions. A `Revert` that turns off one such Undo in both versions makes two passes even without any further moves.
- **Diagnostics** leave `stored_cover_steps` unchanged. `check_invariants()` checks stored lengths, including for ineffective controls. `undone()`, `control()` and `Debug` omit that check. Replay checks the length and counts the links followed.
- **K for both kernels** is in `crates/deve-crdt/src/listed.rs`, with one switch for the tests. The tree's file lost its own.
- **Size at the initial implementation:** 140 lines in the new file, half of them comments, and about 120 more in `store.rs`. The estimate was 130 lines of code.

**What the two reviews of the tree ask of the text:**

- **A wrong answer about one op** of a long cover, B2 and finding 1. No later arrival changes the outcome of the length check. A wrong "no" at either end can move the stored end and escape that check. A wrong "yes" about an absent insert fails at once when the walker tries to hide it. A wrong "yes" about a concurrent delete can pass both the initial and length checks if another delete already hides that character. Merging the delete's branch can still fail an ordinary walker check. `apply_checked_text_wrong_member_of_a_long_cover` exercises these cases. The owner accepts the same D121 limitation for text as for the tree.
- **One pass for an incomplete stored cover** costs `O((P + E + b) log(2 + n))` for `n` events, `P` parents of the Undo, `E` parent links scanned from ancestors at or above the oldest covered op and `b` ops of that intent between both ends inclusive. The walker uses a B-tree set. The chain starts at the stored newest op. Each cascade pays for every such pass in addition to the heap, map and sort costs of propagation. Finding a new Undo's cover separately incurs the author and intent lookups, an optional binary search of the parents, the intent chain walk and the cost of each membership answer (`Store::cover`).
- **Counts of 32 bits,** B1, are right here. A count is at most the number of events, and a replica refuses the event that would make them 2³² − 1 (`CapacityExceeded`). The tree has no such bound. The list ends are `u64`, since the lists can be longer in all.
- **A load that fails,** S1. A text's load has no end of its own: each event is applied as it is read, and the passes are counted then. `hot_a1_a_failed_text_load_reports_its_passes` holds it with a wrong row in a store.
- **The charge of a clone that grows,** finding 3. The text's charge is not a formula: `heap_bytes` reads the capacities, those of a clone too (D106). `heap_is_exact_in_a_clone_that_goes_on_with_undos` clones after 0 to 33 undos and passes the next two doublings, with covers known by their ends and with lists, and compares every length with the allocator: exact but for the maps, whose bounds are held apart.

**Tests, besides these:**

- `long_covers_agree` (`tests/text_differential.rs`): 24 histories of 70 steps in two orders, for lists of at most 0 and 3 ops. After every event, `apply` with and without the optimizations, the reference interpreter and the generator's model agree, and so do `apply_checked` and `apply_admitted`, which ask exactly what a second computation says and walk nothing to judge.
- `a_late_insert_then_cancelled_and_in_force_again`: an undo of 64 and of 65 inserts, reverted, in force again, reverted, with a concurrent insert at seven places. A pass is made exactly for 65 with the late insert before the last covered one.
- `cover/tests.rs`: what is stored and asked, by shape; how far a pass goes, and that its work is parent links; one wrong answer, two in a row and one failure, for every question of 40 histories.
- `apply_checked_text_wrong_inherited_cover`, as in the tree.
- `hot_a1_repeated_undos_of_one_text_intent` (`deve-ledger`): the A3 gate through a store.
- `heap_is_exact_with_covers_and_a_retained_state`: both forms against the allocator.

**Controls,** 24, each a source mutant, all caught, restored and compared. Of the cover: no test of the size; the size off by one; a cover taken over without the question; a question about a parent; no question about the earlier undo; the first undo in place of the newest; an incomplete cover taken over; no check of the length; a pass that ends one op too high, and one that goes to the start; the oldest end wrong; a pass not counted; a report counted; lists of 65 and of 63. Of the moved limit: product builds with 65 and with 9 (they do not compile), and tree lists of 9 and of 7. Of the heap: the lists left out; the newest events left out; a chunk counted by its length; a clone that doubles past a chunk. And a failed load that does not report its passes.

**Gates,** on macOS: fmt, both clippies of the workspace and four of single crates (`deve-crdt` also as a product builds it), and the tests of `deve-crdt` (375), `deve-ledger` (806 with `store-metrics`) and `deve-core` (382). **Still to run,** when the machine is free: the workspace tests, the heavy suites of `deve-crdt` and `deve-ledger`, and the matrix `check`.

**Left:** one start at 12,000 × 12,000, in a line and forked, in the container; the bound on the work of a load.
