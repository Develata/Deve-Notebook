# Review of the text replica's charge

- **What was reviewed:** the change of D106 at `cbe999f42`: `heap_bytes` in `deve-crdt`, its use in `deve-ledger`, and the text in `docs/work/2-p5.md` and `2-p6-9.md`.
- **Reviewer:** Codex (`gpt-6.3-astra`, max), read-only. The author was Claude, so this is the cross-model review that was owed.
- **Asked for:** an allocation nobody counts, a sum of the LRU that drifts, a state reused after a rollback, or a claim in the text that an input refutes.
- **Result:** the main claim holds: none of the first three was found. Five blockers, four should-fixes and three notes. It built and ran nothing, and had neither `deve-core` nor the bench.
- The author checked each finding against the source, and ran the numbers. **All are real.** One is wider than reported (N3).

| # | Finding | Answer |
|---|---|---|
| B1 | A `debug_assert!` in `Chunked::heap` walks every chunk, in a method that promises constant time. | `push` checks the one chunk it has filled. `Chunked::check` walks them all, for every array, in `check_invariants` and in the test of the list. |
| B2 | "At most 1.46 times" is false: an empty clone is charged 484 bytes for 76, an empty replica 592 for 184. | Measured, the same. 1.46 is now the most among the samples that count it. |
| B3 | "102 to 167 MB for 10⁶ one-character ops" is not a range over all inputs. | It is the range of the calibrated ones. The review's two inputs, built and dropped: 171,863,768 bytes for pairs before a kept character, and 298,315,168 for a line whose last op forks from the first (the review gave lower bounds, 171 and 229 MB). |
| B4 | "The memory is the same for the same replicas" is false. | The text names what changed: a clone's last chunk, a counter in each sequence, and the boxes in `Hot`. |
| B5 | `COEFFICIENTS` is still public in `deve-ledger`; D106 says it goes. | It is gone. `spike2-calibrate` keeps the four numbers for P2d's record, `h4` takes its budget from the charge of the replica it means, and a receipt names no coefficients. |
| S1 | The cache's index never shrinks. | 3,211,272 bytes stay after 32,768 documents came and went. It stands beside the budget, at its high-water mark. |
| S2 | Without `store-metrics` the judging replica's check was an empty function, and the test passed. | Its tests are a module that exists only with that feature, and the file says so. |
| S3 | A write before the check could hide an empty cache. | The write is gone. The replica is resident in every shape and size without it, so it hid nothing. |
| S4 | The test's 25% and 1,000 bytes are no bound for other inputs. | Said in the test and in `2-p5.md`: it is for nine shapes with one author. For any input the bound is each map's own error. |
| N1, N2 | The view cache's own sum; ropes and snapshots. | P6 part 9's. |
| N3 | The covers of repeated undos are quadratic and nothing limits them. | Confirmed, and worse in the tree. Below. |

**Checked after the fixes:** 396 cases of the charge against the freed heap with `store-metrics`, 1.000 to 1.124, as before; 270 of them do not need it. **Controls:** chunks of one element too many fail four tests. With the assertion in `push` taken out they fail three: one by `check` on a list, one by `check_invariants` on a replica of 8,194 events, one by the exact sum.

**Gates,** run before this paragraph and the control on the replica were added (the kernel's text tests ran again after it): fmt, both clippies of the workspace and one with the measurement features, 1,996 workspace tests, the bench's 145, the heavy suites in release (`deve-crdt` 359, `deve-ledger` 815) and the matrix `check` pass, on macOS. `deve-core`'s heavy suite did not run. `p2d-h4` ran once to its end, 60 trials; its times are not kept.

**Two changes that lose something.** `spike2-calibrate` compared the store's charge of a warm and a cold replica; its `store_charge` is P2d's formula now, so it compares their counts. The charge itself is held against the heap in `text_charge.rs`. A new receipt has no coefficients where P2d's has four.

**These fixes had no independent review.**

## N3: what repeated undos cost

`n` ops of one intent, then `m` undos of it, each on top of the one before. All of it is valid. Counted by the allocator through `deve-core`'s engine, in release, with the shadow oracle off:

| | Frames | Resident after | Peak of one more write after a new open | Resident after a new open |
|---|---|---|---|---|
| Text, 2,000 × 2,000, both budgets 0 | 1.3 MB | 3 MB | **18 MB** | 0.3 MB |
| the same, both budgets 96 MiB | 1.3 MB | 19 MB, charged | 18 MB | 0.3 MB |
| Tree, 1,000 × 1,000 | 0.7 MB | **172 MB** | | **174 MB** |
| Tree, 2,000 × 2,000 | 1.3 MB | **664 MB** | | **668 MB**, after 4 s |

- **The tree is the first problem.** A pair of a move and an undo of it costs about 170 bytes, half in each of the two `MAIN` trees that a host keeps, the judge's and the view's: 32 in the undo's list, the rest in the set of undos of each move. Both trees are outside every budget, nothing evicts them, and each start builds them again. **So 1.3 MB of legal ops, in two requests, need more memory than the server has (D104), and need it again at each start.** By scaling, 512 MB is reached near 1,750 × 1,750. No host was run in a container to see it stop.
- **Text** costs 4 bytes a pair. The charge counts them, so such a replica does not stay beyond its budget. But no budget is asked while one is built, and a write to a document that is not resident builds it. 12,000 × 12,000 is 576 MB (scaled).
- **Nothing on the way stops it.** `undo.intent` on an intent that is already undone commits, with "nothing visible changed": 1,000 such commands ran on a document, 500 on the tree. Signed entries pass too. The ledger's limits count ops, characters and parent links.
- **Only an `Undo` does this.** A `Revert` names its targets in its own body, so its list is no longer than its request.

### On disk and in a replay

- **The rows are linear.** No row holds a cover. The file has 4.5 MB for 2,000 ops and 8.9 MB for 4,000, the same for text and tree.
- **The work of a replay is quadratic.** In a line of ops the text kernel answers from its critical prefix and asks nothing. One old branch that nobody merged takes that prefix away: one more write to the 2,000 × 2,000 document then asked the index 4,000,000 questions and took 7.5 s, against 0.05 s without the branch. The tree asks for each pair at each start (read, not counted there; 2,000 questions counted for one more undo).
- By scaling, 12,000 × 12,000 would take minutes for each write to that text, and for each start with that tree. A repair of the memory alone does not change this.

## N3: proposal (nothing is built)

### Why sharing alone is not enough

The first idea was that covers of one intent share their storage: a reference to an earlier cover, and the rest. Entries stored for 400 ops and 400 undos, counted on a model, all in one intent but for the second row:

| History | Whole lists | The newest earlier undo in its past, and the rest | The best earlier subset, and the rest |
|---|---:|---:|---:|
| one line | 160,000 | 400 | 400 |
| ten intents in turn | 16,000 | 400 | 400 |
| undo, revert, undo again | 160,000 | 400 | 400 |
| two branches, never merged | 80,000 | 400 | 400 |
| 400 undos, all forked from one op | 160,000 | **160,000** | 400 |
| two branches of 400, undos with parents `(aᵢ, bₙ₋ᵢ)` | 160,400 | **160,400** | **160,400** |

In the last row no cover contains another. So sharing is linear for what people do, and still a square for a writer who wants one.

### Step 1: do not store what the graph says

A cover is a function of the graph: the ops of the intent that are in the undo's past. So it can be computed again.

- **Text.** A cover of at most K ops is stored as today. A longer one stores only its newest op, where the list of the intent's ops is entered; its length is in the event's record already, and so is `low`, which no covered op lies below. When the list is needed, one pass goes down from the undo's own parents to `low`, with one bit for each event, and picks the ops of the intent that it meets.
- **Tree.** The same: a short cover is stored, a longer one is found again by the walk that exists (`MoveTree::cover`). The set of undos of each move becomes their number. `undone()` and `control()` compute the lists; tests, the reference ledger and the bench call them, no path of the product.
- Whether a cover is stored depends on the undo alone, not on the order of arrival. So two trees of the same ops still compare equal.

**The bound: 4 K bytes for each undo in text, 32 K in the tree, and a constant for each op, for every history.** Proposed: K = 64 in text and 8 in the tree, 256 bytes in both. The load model takes 50 ops for an intent in a document, and a move in the tree is one op, so what people do stays as it is. The covers of 12,000 × 12,000 go from 576 MB to 48 KB.

- **Unchanged:** op v1, the rows, every result, the public surface of `deve-crdt`.
- **Changed:** in `deve-ledger` the tree's charge for an undo, today 144 bytes for each covered move.
- **The cost:** a longer list is computed when its undo is reverted, or when a concurrent op makes the kernel go back over it. In text that takes one step for each event between `low` and the undo, where today it takes one for each covered op. A rebuild from a critical prefix never leaves the part it replays.
- **It touches A3.** The gate says that a judgment walks no past, and counts "every op an exact past walk visits". A new undo still walks nothing, since its questions have just been answered. But a `Revert` of an undo of more than K ops walks that undo's past, and P2d-1 took such walks out of the judgments. So step 1 needs a reading of A3 first.
- **The tests it needs:** both kernels against the reference interpreters, on random histories with intents of more than K ops, undos of undone intents, reverts of those, forks and the two-branch case above, with K at 0, 1 and its value; the number of stored entries as an assertion; `heap_bytes` and the tree's charge against the allocator; a cross-model review.

### Step 2: the work

**Step 1 alone does not make the tree safe.** A host needs 4 s to open at 2,000 × 2,000, and much of that work stays. Scaled, a start passes the CLI's 30 s at about 5,500 × 5,500, which is 4 MB of ops.

- **Fewer questions.** When an undo has more candidates than the pass of step 1 has steps to make, a replay uses that pass and not the index.
- **A cheaper count.** While a tree is loaded its moves have numbers, so that a count is one increment in an array and not a lookup in a map.

For 12,000 × 12,000 that is about 3 × 10⁸ steps and 1.4 × 10⁸ increments, in place of as many questions to the index and as many lookups. That should be seconds, but it is an estimate. It is still a square, and it changes a rule of P2c and P2d (a replay asks only the index), so it is a decision of its own.

### The alternatives

| | Bound | Against it |
|---|---|---|
| **Steps 1 and 2** (recommended) | linear memory for every history; the work a square with a small constant | A3 and the replay's rule each need a decision |
| A bit for each pair, no walk | 32 times less than text today: 18 MB for 12,000 × 12,000 | still a square |
| Sharing | linear for a line | a square for the last row above |
| A limit on covered pairs, beside ops, characters and links | memory and work | it is the smallest change, but an op over a limit holds its whole target until somebody raises it. For a document that is so today. The tree has no limit today, and one hostile writer could then stop every change of it |
| The command refuses an undo that changes nothing | none | signed entries and other peers still bring them; it changes a signed answer |

### For the owner

1. **Step 1,** as a change of the kernel. Recommended, and before the server takes ops from anybody else: the tree's case comes back at each start.
2. **The reading of A3,** which step 1 needs: finding an old undo's cover again is not re-validation. Recommended.
3. **Step 2 with it,** or a limit, or neither. Recommended: step 2, then a run at 12,000 × 12,000 in the container. A limit only if a start still takes longer than its deadline, since it can hold the tree.

### Not checked

The figures for 12,000 are scaled, not run. The bounds of step 1 and the times of step 2 are derived, not built. Proposal branches were not run. The programs that gave the numbers are not committed.
