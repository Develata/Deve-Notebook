# The work of a load in forked histories (D114, part 3)

> Historical record. For current scope and status see [work/2-p5.md](../../work/2-p5.md).

Baseline `1852f6e3d`. Status **plausible_but_unaccepted**. Another model family read this record twice and rejected it
twice. The study was then closed by claiming less, not by a third review (§8 says what was read and what was not). It
replaces the partial record of the same name and changes no decision.

Each claim carries one mark. **[P]** proved here (candidate). **[C]** a program compared results on finitely many
histories: evidence, never a proof. **[M]** counted on the real kernels by the author's runs, not reproduced by
others. **[J]** conjectured. **[R]** refuted.

## 0. Answers

1. **The earlier counts are right** [C, M]. A second model that shares no code with the first, and the Rust kernels
   themselves, give the same counters on all 918 loads: 5,427 covers, 17,532 pairs.
2. **Today's worst case** [P]. A text load follows up to order `n⁴E` stored parent links, and a family reaches that
   order with covers of 65 ops, for `E` of every order from `n` to `n²`. Measured by the size of the signed input this
   is degree 5. A tree load is at most quadratic in the input, in the same units.
3. **Undo is not the only cause** [P, M]. A text without any undo already costs order `n³` walker moves and, with
   sibling deletes, order `n⁴` visits to ranges. `m` concurrent deletes of `m` separate characters can hold about
   `12.8 m²` bytes. A limit on undo misses all three.
4. **A near-linear load is not to be expected in general** [J]. Reductions from known hypotheses point that way, even
   for the final text of a history without undo (§7, remark 4). They are not counted as proved here.
5. **For undo in a tree the unit can fall** [P]. One backward pass over the graph per 64 undone intents tells which
   ops are undone, without covers, counts or index questions about covers. One per 64 *undos* gives back the whole
   undo state that a load of a tree leaves today, in order `(n+E)·⌈U/64⌉ + (n+E+g)·log n`, placement apart. That is
   still quadratic for many undos, and on a plain line of edits today's index questions are fewer (§4.4). For a text
   only one move of the walker without cascades is proved, and no better load (§4.2).
6. **No admission limit of the natural kind can bound a load** [P]: one of the class of §5.1 that admits at least one
   undo of many ops. Such a rule never retracts, answers alike in every arrival order, and treats alike ops that
   differ only in ID and own intent. A fixed list of IDs can, or a budget that depends on arrival.
7. **Recommended:** no limit on ops, a cheaper load of trees that can pause, a local stop at a memory budget, and a
   metered trial before a server takes others' ops (§5, policies A and C). No sizes tell beforehand that a target will
   load. The questions for the owner are in §5.3.

## 1. Definitions, cost model, hypotheses

**History.** Events `e_0, …, e_(n−1)` in order of arrival, each after its parents. A parent link goes from an event to
an earlier one. `past(v)` is everything reached from `v` over one or more links. Kinds: primary ops (inserts, deletes,
moves), `Undo(K)` of an intent key `K = (author, intent)`, and `Revert(T)` of a set `T` of earlier controls, all in
its past.

By [Undo §§1–2](../../work/1b-undo.md), rules v1:

- `C(u)` is the set of primaries of key `K` in `past(u)`, for `u = Undo(K)`. It is not empty.
- A control is *effective* iff no effective `Revert` lists it. Listers are later than what they list, so this has one
  solution.
- A primary is *undone* iff an effective undo covers it.

**Sizes.** `E` parent links, `g` listed targets, `U` undos, `s` distinct keys they name, `M_K` and `U_K` primaries and
undos of `K`, `c = Σ|C(u)|` covered pairs, `σ = n + E + g`. Each parent and target is a 32-byte ID in a signed body,
so `σ` is at most the signed bytes. A body is at most 1 MiB, so at most 32,768 parents or targets each. `E` may grow
like `n²` within that cap: every exponent below says what is held fixed.

**Units.** `Q` index questions (`ReplayPast::contains`). `V` links followed to recover a stored cover. `L` entries of
covers and target lists read by `propagate`. *Shifts*, events retreated or advanced by the walker. Not seconds, and
without sequence lookups, sorting and disk reads.

**Stored** per undo ([D114](../2026-12-26-d114-load-work.md)): the tree keeps the list up to 8 ops, then newest,
length and lowest Lamport number. The text keeps up to 64, then both ends and the length. A long cover that is not a
prefix of its key's ops must be walked again each time it is read.

**An author may choose** its parents (any antichain it knows), intents, targets and content. It does not choose
others' ops, nor the order in which a receiver gets concurrent ops. Index answers are exact unless said otherwise.

## 2. What a load costs today

### 2.1 Tree, upper bounds

**Theorem 1 [P, C].** For `TreeLoad`, in every order of arrival,

    Q ≤ g + Σ_K M_K·U_K + U − s,    V ≤ U·E,
    moves filtered ≤ Σ_K M_K·U_K,   listers read in settle ≤ g.

`V` is a function of the graph alone. The proof is in [today.md](today.md). In `σ` both are at most quadratic.
Siblings reach it for `Q` (`m` moves, `u` sibling undos: `mu + u − 1`, that is 144,011,999 for the study's 12,000 by
12,000). The family of §2.3 reaches it for `V`: `(b+k+d)·⌊k/2⌋`. With `E` of order `n²` that is degree 3 in `n`.

**Placement is outside these units, and alone it can be quadratic** [P, from the code]. Let each of `n` events in a
chain create a node. If each node is created under the one before, `is_ancestor` climbs `i` steps for the `i`-th:
order `n²`. If all are created under the root it climbs one each: order `n`. Both histories have the same `n`, `E`,
`g = 0` and `U = 0`. So the sizes give the worst case and no more: two trees of the same sizes can differ by a factor
of order `n`. Nor need a tree fit: the IDs of 17 million nodes, at 32 bytes each, already pass 512 MB.

Also outside: sorting listers (§6). A start loads the tree twice (the judging tree in `open`, the view on first need),
and a refused trial once more [P, from the code].

### 2.2 Text, upper bounds

**Lemma 2 [P, C].** In one `propagate` each control contributes at most once. So it reads at most `c + g` entries and
at most `U` stored covers.

**Theorem 3 [P, C].** Let `P_i = i(i+1)/2 + i + 2`. A text load makes at most `Σ P_i ≈ n³/6` propagations, about
`n³/6` shifts, and

    L ≤ (c+g)·Σ P_i,     V ≤ E·Σ i·P_i ≈ n⁴E/8.

The proofs are in [today.md](today.md). With `n + E ≤ σ`, `n⁴E ≤ (256/3125)·σ⁵`. The three orders of delivery used in
the suite change `L` in 97 of 102 histories and `Q` in 93 [C]: today's work depends on the order too.

### 2.3 The family that reaches it

In a history of size `k` one intent has 65 ops on a chain and `k` sibling undos. `k` `Revert`s each list one of the
undos and the `Revert` before it, so that turning the last one on or off turns all undos. Then `k` inserts alternate
between a branch without these controls and one with them, and `k` rounds of a join and an early insert make the
kernel replay everything.

**Theorem 4 [P].** Such histories have `n = Θ(k)` and `V = Θ(n⁴E)`, for `E` of every order from `n` to `n²`: degree 5
in `n` when `E = Θ(n)`, and 6 when `E = Θ(n²)`. In `σ` the first case has degree 5 and the second only 3. The history,
the proof and the exact counts are in [today.md](today.md). The Rust kernels give these counts [M]. Bodies stop at
32,768 parents, so for `n → ∞` in the real format `E = O(n)` and the degree is 5. Fits at the sizes a test can run
come out up to one power too low, so the proof carries the exponent.

### 2.4 Text without undo

**Theorem 5 [P, M].** Without any control the rebuilds of that family still shift order `n³` events, so the bound on
shifts is reached.

**Theorem 13 [P, C, M].** Let `ρ` be the number of character ranges stored for all deletes. Today a text without
controls visits at most order `n²ρ ≤ n⁴` of them, and a history of order `n` events and links reaches that order.

The proofs are in [today.md](today.md). With controls the upper bound of Theorem 13 does not hold as it stands: a
cascade can flip one delete often in one move (§7). The `O(n² log n)` of [Eg-walker
§3.7](https://arxiv.org/html/2409.14252v1#S3.SS7) is for one replay of the graph. This kernel follows the arrival
order and starts a new replay after each clear.

**Memory [M].** `m` one-character inserts at the front of a line and then `m` sibling deletes of the whole text, after
one unrelated root: 877,220, 3,322,924, 12,932,372 and 51,025,208 bytes at `m` = 250, 500, 1000, 2000. The walker
keeps the exact ranges of each delete (`pool`), `m` ranges for each. Without the unrelated root the walker holds none
of them and the last value is 473,132. If the rate holds, about 6,300 deletes fill 512 MB, from a few megabytes of
signed input [J: extrapolated from 2,000]. The store does not refuse such a replica. It reads the charge after the op
and does not keep a replica over `replica_budget`, so each use builds it again [P, from `hot.rs`].

## 3. Lower bounds

For every algorithm nothing is proved (§7, remark 4). Writing out every cover, and storing covers as edits of single
IDs, are quadratic at worst ([candidates.md](candidates.md)). That says nothing about other ways.

## 4. What does better

### 4.1 One pass backwards

Keep one word per event, with one bit for each of 64 keys. Go through the events backwards, set the bit of its key at
each effective undo, and OR each word into those of the parents. A primary whose word has the bit of its key is
undone.

**Theorem 9 [P, C].** This finds the undone ops in `n + g + s + (n+E)·⌈s/64⌉` units, with no index question and no
cover. A unit is one event, link, target or key, handled in a bounded number of steps on words.

The proof is in [tree-load.md](tree-load.md). Events, links and keys must first be numbered, which a tree's store does
not do: `n + E + g` map lookups, and 4 bytes for each until the load ends.

### 4.2 One move of a text's walker

Today a move between two versions shifts a control by a cascade through counts. The undone ops of the wanted version
can come from the pass of §4.1 instead.

**Theorem 10 [P, C].** Let the walker stand at one version and be wanted at another, both closed under parents, and
let the undone ops of both be known. Then *show* what is undone only in the first, *shift* the primary ops, and *hide*
what is undone only in the second, in this order. No step meets a state that the walker refuses. Each op shifts at
most once and flips at most once, and each delete has its ranges visited at most twice. Both other orders fail.

The proof is in [text-load.md](text-load.md). It speaks about one move. For a load see §7.

### 4.3 Other ways

[candidates.md](candidates.md) lists six: sharing between siblings, persistent unions, bit sets, runs, edits, ranks on
chains. A history that defeats it is known for each. All but the first need a pass or a walk, so Q1 too. The first
needs neither: siblings with the same key and the same parents have the same cover, so one selection by the index can
serve them all. It does nothing for undos that each have a parent of their own.

### 4.4 A tree's stored undo state, given back

The pass of §4.1 gives bits. A later live op needs more: reverting one of two undos of `x` leaves `x` undone, which a
bit cannot tell. So a load must end with the counts and the stored covers.

**Theorem 12 [P, C].** For a **tree** the events in order of arrival are enough to find every stored cover form and
the number of effective undos on each move: the undo state that a load leaves today. It takes one backward pass per 64
*undos*, no index question for a cover, and order

    (n + E)·⌈U/64⌉ + (n + E + g)·log n

steps on words of 64 bits, placement apart. This is an order. No constant is claimed. The proof is in
[tree-load.md](tree-load.md): one bit per undo in place of one per key, and the sums of its columns.
[`restore.py`](restore.py) finds the forms and numbers of the tree of `literal.py` on 918 loads [C].

**Neither way is always the cheaper one [C].** For `m` moves of one intent and `m` sibling undos today asks order `m²`
questions, and the pass takes order `m²/64` steps. On a line of `m` moves and `m` undos, of one intent or of `m`,
today asks `m` questions and the pass still takes order `m²/64`. So a load should change over only when its questions
have cost as much as the pass would.

**Not for a text.** A text also stores `low`, the oldest op that an event reaches. For a delete that is the oldest op
whose characters it hides, known only once the delete is placed. A pass over the graph does not give it.

**What stays an error.** The pass does not replace the checks that keep a replica sound. A `Revert` of an undo outside
its past would pass it unseen [C]. So a load still refuses an ID twice, a missing parent, a move of a node that is
reserved or not yet created, a `Revert` whose targets are none, out of order, no controls, not older or outside its
past (one index question for each target), and an undo that covers nothing. The last is found later than today, at the
end of the load. What a damaged store would no longer show is in Q1.

## 5. Policies

### 5.1 Limits

Take the rules that (1) decide each op when its dependencies are decided, from what has been seen, without chance or
clock; (2) never change a verdict; (3) admit the same set in every order that delivers dependencies first; and (4)
treat alike two ops that differ only in their ID and own intent. Exact wording and proof: [limits.md](limits.md).

**Theorem 11 [P, C].** For a rule with 1 to 3 the verdict on an op depends on the op and its ledger past alone. If it
also has 4, then of any number of ops that differ only in ID and own intent it admits all or none.

So a rule of this class that admits one undo of `m` admitted ops admits any number `k` of its siblings, with `km`
pairs: it bounds one op and not a load. Without 3 or 4 this fails: a fixed list of IDs gives up 4, and a budget on the
running total gives up 3 and lets arrival pick the winners [C, controls]. A limit on what is stored is no such rule,
since it retracts.

### 5.2 Three policies

**A. No limit, a cheaper load that can pause.** §4, for trees. The load runs in steps of one event and its links,
holds one cut, and publishes nothing until done. What is known, by part:

| Part | Time | Memory |
|---|---|---|
| A tree's undo state | with the pass, Theorem 12: quadratic at worst, over 64 | order `n + E + g` |
| A tree's placement | quadratic at worst, whatever the sizes say (§2.1) | order `n`, which can exceed a server |
| A text | nothing below §2.2 to §2.4 is claimed (§7) | quadratic at worst: the ranges of deletes |

So A does not promise that a target always loads. A pause lets other work run between two steps. It frees no memory,
and one step can be long: placing a move climbs up to `n` ancestors, and in §2.3 the last `apply_admitted` of a text
alone follows order `k⁴` links when `E = Θ(n)` [P, by one round of the proof].

A therefore needs a stop at a memory budget, for trees as for texts, and **where it strikes, A has the fault of B**. A
stopped text cannot be shown, edited or exported as Markdown on that device, and later ops of it stay recorded without
a verdict. A stopped tree is worse: without it no document has a path and no op of the tree can be judged, and today
`open` loads it first, so the repository would not open at all. What should be left then is Q2. Unlike B the stop is
local: a device with more memory still loads the target, and a larger budget or a better loader ends it.

**B. A limit on the stored graph.** Everything is admitted and synced. A target over a monotone
`f(n, E, g, Σ M_K U_K)` is not materialized. As it stands this does not fit together: judging a later op needs the
replica that B refuses to build. So later ops stay recorded without a verdict, or judgment has to do without a
replica.

**C. Refusal at the door.** Before a server takes a delivery it asks the engine whether the target would still load
within its budget. This is the *Load interface* of the signed `docs/work/5-sync.md` (on `main`, read at `020fa674a`).
It is local, comes before anything is stored, and is no verdict on the op.

| | A | B | C |
|---|---|---|---|
| **A start** | open returns, the tree loads in steps, twice as today or once if shared | fast, or the target is closed | as today for what was taken before |
| **512 MB server, others' ops** | no bound: placement, texts and memory can pass any budget, so it needs the stop, and C before it takes ops | bounded, and any member can close a document, or the one tree, for all and for good, since a graph only grows | bounded; which siblings get in depends on order; the sender keeps the rest |
| **A user whose tree is over** | over the memory budget: what Q2 leaves, until the budget or the loader is better | no paths, no moves, no writes; no op can shrink the graph; only raw export | own store loads; the server lags behind |
| **Meanwhile: read, write, export** | see Q2 | other targets as usual | reads as usual |
| **Changes** | Q1's list for trees | an owner decision on a new, permanent state | nothing signed |

**Recommendation: A** for trees, with the stop, and C as `5-sync.md` already asks for it. C cannot be answered well
from `n`, `E`, `g` and `U`. They give only the worst case, order `n²` steps to place a tree and `n⁴E/8` links for a
text, which would refuse ordinary histories. The answer comes from a trial load on a scratch replica with a meter,
before anything irreversible, and is Limit at the budget. The meter has to charge

- index questions, links followed, entries read, shifts, and the ranges that shifts and flips visit;
- the ancestors climbed in placement;
- the peak memory of the replica and the walker, and of the trial itself beside the replica in use;
- the cold loads that the delivery sets off, and every op that it wakes, as `5-sync.md` says.

It has to sit inside `propagate`, `rebuild` and `is_ancestor`, since one call can be the whole cost. A refusal costs
up to the budget, again at each retry. I advise against B. It turns a slow target into a closed one, for everybody and
for good, by the act of one member.

### 5.3 The owner's questions

**Q1. When index questions about covers have cost a tree's load as much as one pass over its graph would, may it find
the remaining covers by that pass?**

*Now.* A load asks the store's index what each old undo covers. With `M` moves of one intent and `U` sibling undos
that is order `M·U` questions. The owner chose the index in P2c (item 1, 2026-12-07), against a walk that counts as
materialization. D114 (2) then allowed one pass over the replica's own graph, but only to find a stored cover *again*.

*What a pass changes.* No way here is below quadratic at worst. The pass takes order `(n+E)·U/64`: it serves 64 undos
at once, and its step works on a word in memory where a question reads rows of the index. On a plain line of edits
today's way is cheaper, of order `n` (§4.4). So the load would start as today and change over only when its questions
have cost as much as the pass. Loads that never get there stay as they were signed.

*What would be noticed less.* A covered move whose `ops` record is missing or not admitted, or whose own index row is
missing, would still stop the load with today's error, by one lookup for each op. Given up, in loads that change over:
the error when the index falsely says yes about a concurrent move with the same or a higher Lamport number, and the
error for a damaged row deeper in the index. No index answer enters a cover that the pass finds, so that cover is
right, also where today's would be wrong unseen, which D121 (3) accepts. But the bad row stays unnoticed until a live
op asks about it.

*Options.* (a) No change: loads stay as §2 says. (b) Trees, with the change-over and the lookup. Texts are no option
now: no pass is known that gives back what a text stores (§4.4). (c) Less than (b): only siblings with the same intent
and the same parents share one selection by the index (§4.3). No walk enters a load. An author defeats it by giving
each undo its own parent. Which signed passages it touches, and what it would no longer notice, is not listed.

*Recommended:* (b), since a server has to load what others wrote. (c) is enough if only the ordinary fork matters:
many undos of one thing from the same version.

*Cost of (b).* A signed choice is reversed for such loads. S1 §9 gets an erratum, P2c, P2d, P5 and the plan's A3
definition get exceptions, and the public description of `TreeLoad` changes, though no signature does. The full list
is in [signed-text.md](signed-text.md). The kernel has two ways to find a cover, which a differential test must keep
equal. A load that changes over needs 8 bytes for each event, and 4 for each event, link and target. No result, stored
row or op format changes. Until the owner has decided, nothing of §4 is built.

**Q2. What should a device still do while its tree loads, or when the memory stop has struck its tree?**

*Now.* Nothing: `open` loads the judging tree before it returns.

*What is possible without a tree.* Raw export of the stored log. Sending admitted frames to a peer, but only until a
Limit ends the session: when the peer offers ops that need a judgment, this device answers Limit, and by `5-sync.md`
that ends both directions and drops what was still on its way out. Nothing unrecorded is acknowledged. A later
comparison starts anew, and nobody guarantees one. Listing, moving and creating wait for the tree.

*Options.* (a) Nothing, with progress shown. (b) Raw export, and sending until a Limit ends the session. (c) Also
reading a document by its ID once its own text is loaded, marked "place not known yet".

*Recommended:* (c), read-only: no edit until the tree is there. A damaged store still stops everything as it does
today, and a load that waits must not look like one that failed.

*Cost of (c).* The engine has one more state, which every caller must handle, and a reader may see a text without its
place. For (b) and (c) sync gives no promise that a peer has all it was sent.

**No third question.** Whether sibling deletes may share their ranges in the walker concerns memory alone (§7) and
changes no result and no signed text. It can wait for a work item on texts.

## 6. The two code ideas

Neither touches `Q`, `V` or `L` or lowers an exponent. Op v1, stored rows, results, errors and their order, the public
surface and the A3 counters are untouched [P, from the code].

- **(a) `e1b824c2a`: order a tree's listers once, in `settle`.** For `k` undos and `k` full `Revert`s the live tree
  shifts `k²(k−1)/2` listers, as a load did before, and a load now none [M].
- **(b) `425364e6b`: queue each text target once.** At `k = 4` the last `Revert` queues 28 controls where it queued 52
  [M]. The visits are the same, in the same order.

Another model family reviewed both: no blocker, and three gaps in the tests, closed in `fe10bd28f`.

## 7. Not proved

Remarks. Nothing in §5 rests on them, and none of them carries the mark [P].

1. **A text's load by moves of Theorem 10 alone.** With one walker kept from the first event, each event needs at most
   two versions. That suggests order `n²` shifts and order `nρ` visits to ranges, beside `2n` passes. The model
   [`moves.py`](moves.py) reaches the right states on 150 histories [C]. Missing: a kernel that clears and rebuilds
   its walker. A rebuild sets the effect version from the final undo counts (`egwalker.rs`, `rebuild`), so whole bits
   or counts must survive what the moves replace. A load must also leave counts, covers and `low` as today, and the
   sequence lookups are not counted.
2. **Cascades while they are cheap, and then such moves.** A meter over the whole load can bound entries and links. It
   does **not** bound the visits to ranges. The second review's example: one delete of `m` separate inserts, then `m`
   pairs of its undo and the revert of that, then `m` turns to an unrelated branch. A turn costs `3m` entries, far
   within the allowance, yet flips the delete `2m` times, and each flip visits `m` ranges: order `m³`, with `ρ = m`.
   Counted: 1,088, 8,448 and 66,560 visits at `m` = 8, 16, 32, against 192, 768 and 3,072 by moves alone [C]. Missing
   too: a record of the flips and shifts already done, since the kernel changes the effect counts before the document
   (`walker.rs`, `apply_control`), and the charge of the way back. After a crash the meter starts again.
3. **Equal lists of ranges, shared.** The siblings of §2.4 delete the same `m` characters, so they would hold one list
   of `m` ranges in place of `m` lists: memory of order `m` in place of `m²`. This bounds **no time**: the example
   above has one delete and one list. Nor does it bound all memory: if delete `i` has a parent of its own and removes
   the characters `i` to `m`, all lists differ. I know no bound below cubic for the time of a text with deletes.
4. **Lower bounds for every algorithm.** By the reductions in [lower-bounds.md](lower-bounds.md), neither the sizes of
   all covers nor the final text of a history without undo can be found in `O((n+E)^(2−ε))` if the orthogonal vectors
   hypothesis holds, and the undone ops for many keys not in `O((n+E)^(4/3−ε))` if the 3SUM or the APSP hypothesis
   holds. The hypotheses are unproved, and I did not check their original statements for randomized algorithms.

## 8. Evidence

From this folder, each within a minute. A control plants one defect, which the check it names must catch.

    gtimeout 55s python3 -B check.py     # first model, 1.5 s
    gtimeout 55s python3 -B verify.py    # second model, bounds, reductions, 19 controls, 4 s
    gtimeout 55s python3 -B restore.py   # Theorem 12 and the errors that stay, 4 controls, 2 s
    gtimeout 55s python3 -B moves.py     # Theorems 10 and 13, remark 2 of §7, 5 controls, 4 s
    gtimeout 100s python3 -B kernel.py   # the Rust kernels, 15 s, see its header

- [`model.py`](model.py) and [`check.py`](check.py) are the earlier run's. [`literal.py`](literal.py) follows the Rust
  functions event by event. It does not model characters: a delete there hides a character of event 0.
- [`verify.py`](verify.py) compares both on 918 loads (102 histories, 3 orders, 3 list limits), tests the bounds of
  Theorems 1, 3 and 9, and gives the numbers that `crates/deve-crdt/tests` asserts: 997 questions, 754,272 and
  1,780,920 links, 771,039 entries.
- [`kernel.py`](kernel.py) runs 1,908 loads through [`probe/`](probe): 12,402 counters equal those of `literal.py`, at
  the baseline and with both commits of §6. Last run for `e601e30e5`. Of what it uses only `deletes` in `moves.py` was
  edited since, and gives the same histories.

**What another model family read.** Twice, and rejected each time. *Found to hold:* Theorems 1, 2, 3 and 5 (first
review); Theorem 13, the induction for covers in Theorem 12, the order of the steps in Theorem 10, and the refusal
without a receipt (second). *Found to hold with a small repair, made and not read since:* Theorems 4, 9 and 11. *New
wording that nobody has read:* the order of the cost in Theorem 12, Theorem 10 as a statement on one move, the
change-over and option (c) in Q1, and [signed-text.md](signed-text.md). No review speaks of
[candidates.md](candidates.md).

**Refuted on the way [R].** By the second review: an exact ceiling for Theorem 12 without the reading of the column
sums (30 chained moves of one intent and 64 sibling undos pass it); the `low` of a text from the graph alone (insert
`a`, append `b`, delete `b`, undo the delete); "the sizes certify a tree's load" (§2.1); order `nρ` range visits for
cascades under a meter, and shared lists as a bound on time (§7); "the pass changes seven signed sentences and S1 §9
stays". While correcting: "the pass is always cheaper" (§4.4). Earlier: "no admission limit can bound a load" without
symmetry (§5.1); one bit per op as enough for a load (§4.4); a meter for each cascade; sizes added over parents.

**Debt.** *Serious:* the unread parts above. *Minor:* the pass exists in Python only; the constant between `n⁴E/8` and
the family is not settled; placement and sequence costs are read from the code, not counted; the bytes of §2.4 are the
kernel's own estimate. *Not measured:* any time. *Open:* §7.

**Prior work.** Move-op trees ([Kleppmann et al.](https://martin.kleppmann.com/papers/move-op.pdf)) and Xi's group
undo state no bound for lists of `Revert`s. Chain ranks: [Kritikakis and Tollis](https://arxiv.org/abs/2404.17954).
