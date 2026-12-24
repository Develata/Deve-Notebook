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

**Checked after the fixes:** 396 cases of the charge against the freed heap with `store-metrics`, 1.000 to 1.124, as before; 270 of them do not need it. A chunk one element too large fails four tests, by the assertion in `push` or by `check`, and three by `check` alone with that assertion taken out.

**Gates:** fmt, both clippies of the workspace and one with the measurement features, 1,996 workspace tests, the bench's 145, the heavy suites in release (`deve-crdt` 359, `deve-ledger` 815) and the matrix `check` pass, on macOS. `p2d-h4` ran once to its end, 60 trials; its times are not kept.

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

- **Text.** A cover of at most 16 ops is stored as today. A longer one stores only its newest op; its length and its lowest op are in the event's record already. When it is needed, one pass over the events between those two, with one bit for each, gives the list. The rule looks at the undo alone, not at the order of arrival.
- **Tree.** An undo keeps the intent it names, and no list; the walk that finds a cover exists (`MoveTree::cover`). The set of undos of each move becomes their number. `undone()` and `control()` compute the lists; tests, the reference ledger and the bench call them, no path of the product.

**The bound: at most 64 bytes of cover for each undo in text, and a constant for each op in the tree, for every history.** The covers of 12,000 × 12,000 go from 576 MB to 48 KB.

- **Unchanged:** op v1, the rows, every result, the public surface of `deve-crdt`.
- **Changed:** in `deve-ledger` the tree's charge for an undo, today 144 bytes for each covered move.
- **The cost:** a longer list is computed when its undo is reverted, or when a concurrent op makes the kernel go back over it. That takes one step for each event since the oldest covered op, where today it takes one for each covered op. A rebuild from a critical prefix never leaves the part it replays.
- **It touches A3.** The gate says that a judgment walks no past, and counts "every op an exact past walk visits". A new undo still walks nothing, since its questions have just been answered. A `Revert` of an undo of more than 16 ops (in the tree, of any undo) would walk that undo's past. So A3 needs a reading.
- **The tests it needs:** both kernels against the reference interpreters, on random histories with intents of more than 16 ops, undos of undone intents, reverts of those, forks and the two-branch case above, with the limit at 0, 1 and 16; the number of stored entries as an assertion; `heap_bytes` and the tree's charge against the allocator; a cross-model review.

### Step 2: the work

When an undo has more candidates than the pass of step 1 has steps to make, a replay could use that pass and not the index. For the text of 12,000 × 12,000 that is about 3 × 10⁸ simple steps in place of 1.4 × 10⁸ questions to the index. It changes a rule of P2c and P2d (a replay asks only the index), so it is a decision of its own. The tree would still count each pair.

### The alternatives

| | Bound | Against it |
|---|---|---|
| **Step 1, then step 2** (recommended) | linear memory for every history | A3 needs a reading; the tree's work stays quadratic |
| A bit for each pair, no walk | 32 times less than text today: 18 MB for 12,000 × 12,000 | still a square |
| Sharing | linear for a line | a square for the last row above |
| A limit on covered pairs, beside ops, characters and links | memory and work | an op over it is held, so what a replica admits depends on one more limit; one that is safe for the tree also holds the undos of a large import |
| The command refuses an undo that changes nothing | none | signed entries and other peers still bring them; it changes a signed answer |

### For the owner

1. **Step 1,** as a change of the kernel. Recommended, and before the server takes ops from anybody else: the tree's case comes back at each start.
2. **The reading of A3:** the walk that finds an old undo's cover again is not re-validation. Recommended.
3. **Step 2, or a limit, or neither.** After step 1 a hostile writer can still make one document, or a start, slow for minutes. Recommended: step 2 after step 1, and a limit only if the count then says that it is needed.

### Not checked

The figures for 12,000 are scaled, not run. The bounds of step 1 are derived, not built. Proposal branches were not run. The programs that gave the numbers are not committed.
