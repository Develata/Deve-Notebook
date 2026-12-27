# The work of a load in forked histories (D114, part 3)

Baseline `1852f6e3d`. Status **plausible_but_unaccepted**. Another model family read the first version and rejected
it: Theorems 1, 2, 3 and 5 held, the others needed the repairs now made (§8). The repaired parts are candidates until
they are read again. This record replaces the partial one of the same name. It changes no decision.

Each claim carries one mark. **[P]** proved here (candidate). **[C]** a program compared results on finitely many
histories: evidence, never a proof. **[M]** counted on the real kernels by the author's runs, not reproduced by
others. **[J]** conjectured. **[R]** refuted. *Conditional* after a mark: the reduction is proved, the hardness
hypothesis it starts from is not.

## 0. Answers

1. **The earlier counts are right** [C, M]. A second model that shares no code with the first, and the Rust kernels
   themselves, give the same counters on all 918 loads: 5,427 covers, 17,532 pairs.
2. **Today's worst case** [P]. A text load follows up to order `n⁴E` stored parent links, and a family reaches that
   order with covers of 65 ops, for `E` of every order from `n` to `n²`. Measured by the size of the signed input this
   is degree 5. A tree load is at most quadratic in the input.
3. **Undo is not the only cause** [P, M]. A text without any undo already costs order `n³` walker moves and, with
   sibling deletes, order `n⁴` visits to ranges. `m` concurrent deletes of `m` separate characters can hold about
   `12.8 m²` bytes. A limit on undo misses all three.
4. **No load can be near linear in general** [P, conditional]. The final text alone needs `(n+E)^(2−o(1))` steps under
   the orthogonal vectors hypothesis, without any undo. So a linear load cannot be the aim.
5. **For undo in a tree the unit can fall** [P]. One backward pass over the graph per 64 undone intents tells which
   ops are undone, without covers, counts or index questions about covers. One per 64 *undos* gives back the whole
   undo state that a load of a tree leaves today, in order `(n+E)·⌈U/64⌉ + (n+E+g)·log n`, placement apart. That is
   still quadratic for many undos, and on a plain line of edits today's index questions are fewer (§4.4). For a text
   only one move of the walker without cascades is proved (§4.2). No better bound for a whole load of a text is
   claimed.
6. **No admission limit of the natural kind can bound a load** [P]: one that never retracts, gives the same answer in
   every arrival order, and treats alike ops that differ only in ID and own intent. A rule outside that class can,
   such as a fixed list of IDs, or a budget that depends on arrival (§5.1).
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
covers and target lists read by `propagate`. *Shifts*, events retreated or advanced by the walker. They are not
seconds. They leave out sequence lookups, sorting and disk reads.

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

`V` is a function of the graph alone.

*Proof.* A `Revert` asks once per target. An undo asks at most once about the newest earlier undo of its key, and the
first undo of a key has none. It asks at most once about each earlier move of its key. `settle` runs after all events
are recorded, visits each control once, and reads each lister entry at most once. It recovers each effective undo at
most once. The walk expands an event once, so each pop is a distinct parent link. The stored form, the test "is a
prefix" and the walk depend on the final sorted lists only. ∎

In `σ` both are at most quadratic. Siblings reach it for `Q` (`m` moves, `u` sibling undos: `mu + u − 1`, that is
144,011,999 for the study's 12,000 by 12,000). The family of §2.3 reaches it for `V`: `(b+k+d)·⌊k/2⌋`. With `E` of
order `n²` that is degree 3 in `n`.

**Placement is outside these units, and alone it can be quadratic** [P, from the code]. Let each of `n` events in a
chain create a node. If each node is created under the one before, `is_ancestor` climbs `i` steps for the `i`-th:
order `n²`. If all are created under the root it climbs one each: order `n`. Both histories have the same `n`, `E`, `g
= 0` and `U = 0`. So the sizes give the worst case and no more: two trees of the same sizes can differ by a factor of
order `n`. Nor need a tree fit: the IDs of 17 million nodes, at 32 bytes each, already pass 512 MB.

Also outside: inserting listers by ID shifts up to `g` times the number of `Revert`s, `k²(k−1)/2` in a family of `k`
undos and `k` full `Revert`s [C]. A start loads the tree twice (the judging tree in `open`, the view on first need),
and a refused trial once more [P, from the code].

### 2.2 Text, upper bounds

**Lemma 2 [P, C].** In one `propagate` each control contributes at most once. So it reads at most `c + g` entries and
at most `U` stored covers.

*Proof.* The heap gives indices in descending order. Handling `t` pushes only targets of `t`, which are smaller. So
all listers of `t` are handled before `t`, `t` is handled once, and it contributes only if its bit changed. ∎

**Theorem 3 [P, C].** Let `P_i = i(i+1)/2 + i + 2`. A text load makes at most `Σ P_i ≈ n³/6` propagations, about
`n³/6` shifts, and

    L ≤ (c+g)·Σ P_i,     V ≤ E·Σ i·P_i ≈ n⁴E/8.

*Proof.* Event `i` causes at most one rebuild. It replays events `j < i`. The move before `j` shifts each earlier
event at most once, since `diff` takes the symmetric difference, and `j` itself propagates once. That is at most
`Σ_{j<i}(j+1) = i(i+1)/2`. The move to the parents of `e_i` adds at most `i`, and `e_i` at most two, for the effect
and the prepare version. By Lemma 2 each propagation reads at most `i` covers, each at most `E` links. ∎

With `n + E ≤ σ`, `n⁴E ≤ (256/3125)·σ⁵`. The three orders of delivery used in the suite change `L` in 97 of 102
histories and `Q` in 93 [C]: today's work is a function of the graph **and** the order.

### 2.3 The family that reaches it

Take `k ≥ 2`, `b ≥ 65`, `w ≥ 0`. Deliver, in this order: an isolated insert `z` of key 0; a chain of `b` inserts of
key 0 starting at `a`; two complete layers of width `w` (if `w > 0`); a chain of `k` other inserts with tip `p`; undos
`u_1 … u_k` of key 0, each with parent `p`; reverts `r_1, …, r_k`, where `r_i` lists `u_i` and `r_(i−1)` and has them
as parents; `k` inserts in turn on the tips of `z` and `r_k`; `k` rounds of an insert joining both tips and an insert
with parent `a`, which are the next two tips. Put `d = w² + 2w − 1`, or 0 for `w = 0`. Then `n = b + 6k + 1 + 2w`, `E
= b + 8k − 2 + d`, `c = bk`.

**Theorem 4 [P].** `V ≥ (b+k+d)·k⁴/2`. For `b = 65` and `w = ⌊k^(α/2)⌋` with `1 ≤ α ≤ 2` the history has `n = Θ(k)`,
`E = Θ(n^α)` and `V = Θ(n⁴E)`: degree 5 in `n` for `α = 1`, degree 6 for `α = 2`. In `σ` the case `w = 0` has degree 5
and `w = k` only 3.

*Proof.* (i) *Each read costs `b+k+d` links.* Every cover is the `b` inserts of the chain. The key's first op is `z`,
so no cover is a prefix and each read walks. From `p` down to `a` it pops one link per chain event, so `b + k`. The
layers add `w + w² + w − 1`.

(ii) *A crossing reads `S = k + k(k+1)/2` covers.* A crossing moves the prepare version from one without controls to
one with all of them. It advances in arrival order. Each `u_i` contributes its cover: `k` reads. Before `r_i` is
advanced, `u_i` and `r_(i−1)` are effective, `u_(i−1)` and `r_(i−2)` are not, and so on in turn, by induction.
Advancing `r_i` turns `u_i` and `r_(i−1)` off. That frees `u_(i−1)` and `r_(i−2)`, which turn on, and so on down. So
all of `u_1 … u_i` change: `i` reads. The way back undoes the same steps.

(iii) *Each round makes at least `k` crossings.* The join is the only tip, so the walker is dropped. The next insert
has parent `a`, whose past lacks `z`. `z` came first, so no non-empty prefix of the arrivals lies in that past, and
the walker is rebuilt from the empty version. The replay meets the `k` inserts that alternate between the branch of
`z`, without controls, and that of `r_k`, with all. Each is a crossing.

Together `k` rounds, `k` crossings, `S ≥ k²/2` reads, `b+k+d` links. ∎

The exact counts [P, C]: with `δ = k mod 2` and `B = k(2k+1+δ)`,

    reads R = (k+2+B)·S + 2k²,  V = (b+k+d)·R,  L = b(R+2k) + k²(k+2+B).

Without the rounds there is no rebuild: `R = (k+2)·S`, so 20 reads at `k = 2`, and one power is lost. With `b` of
order `k`, `L` has degree 5 as well. The Rust kernels give these numbers [M]. They are integers without a bound; the
kernel's counters saturate and came nowhere near that.

*Range.* The layers need a fan-in of `w`. Bodies stop at 32,768 parents, so for `n → ∞` in the real format `E = O(n)`
and the degree is 5. The degree 6 describes sizes up to `w = 32,768`. A cover needs more than 64 ops to be walked in a
text, more than 8 in a tree. Rows below with `b = 4` lower both limits to 3, so that small sizes show the degree. In
the product such a cover costs no link at all.

**The 15.9 s of the study** [P, C for the counts]. The text fork of 12,000 inserts and 12,000 sibling undos has `V =
0` and `Q = 11,999`. Its cost is `L = (3u−1)m = 431,988,000` and `(2u−1)m = 287,988,000` flips in the prepare version.
No time was attributed to a loop.

### 2.4 Text without undo

**Theorem 5 [P, M].** Drop all controls from the family. The rebuilds alone shift at least `k³` events, so the bound
of order `n³` on shifts is reached.

*Proof.* The inserts that hung on `r_k` now hang on `p`, the tip of the chain of `k` inserts. Then as (iii): each
alternation retreats or advances that chain. ∎
Measured on the kernel: 18,281, 141,265, 1,110,945 and 8,812,353 shifts at 66, 130, 258 and 514 events.

**Theorem 13 [P, C, M].** Let `ρ` be the number of character ranges stored for all deletes. Today a text without
controls visits at most order `n²ρ ≤ n⁴` of them, and a history of order `n` events and links reaches that order.

*Proof.* Each shift of a delete visits each of its ranges (`count_targets`), and one move shifts it once. There are
order `n²` moves, since each event replays at most the ones before it once (Theorem 3), and order `n` ranges per
delete. For the family take an unrelated root, `m` inserts at the front of the line, `m` sibling deletes of all of
them, their join, then `m` turns between the join and the root. A record never spans two ops, so each delete has `m`
ranges and each turn visits `m²` of them: order `m³`. Then `m` rounds as in §2.3 replay all turns: order `m⁴`. ∎ With
controls the upper bound does not hold as it stands: a cascade can flip one delete many times in one move (§7).
Counted: 9,648, 143,072 and 2,194,368 visits at `m` = 8, 16, 32. The kernel makes the same number of shifts [M].

[Eg-walker §3.7](https://arxiv.org/html/2409.14252v1#S3.SS7) states `O(n² log n)` for one replay of the graph. It does
not apply here: this kernel follows the arrival order and starts a new replay after each clear.

**Memory [M].** `m` one-character inserts at the front of a line and then `m` sibling deletes of the whole text, after
one unrelated root: 877,220, 3,322,924, 12,932,372 and 51,025,208 bytes at `m` = 250, 500, 1000, 2000. The walker
keeps the exact ranges of each delete (`pool`), `m` ranges for each. Without the unrelated root the walker holds none
of them and the last value is 473,132. If the rate holds, about 6,300 deletes fill 512 MB, from a few megabytes of
signed input [J: extrapolated from 2,000]. The store does not refuse such a replica. It reads the charge after the op
and does not keep a replica over `replica_budget`, so each use builds it again [P, from `hot.rs`]. The [review of
D70](../2026-12-20-d70-codex-review.md) already derives order `m²` ranges for a rebuilt walker. New here are the
bytes, and that one unrelated root keeps them resident.

### 2.5 Why small sizes mislead

| Work | Proved degree in `k` | Fitted at small sizes |
|---|---:|---:|
| Text `V`, `w = 0`: `b = 65`, `k` = 12…48; `b = 4`, `k` = 8…32 | 5 | 4.11; 4.54 |
| Text `V`, `w = k`: the same | 6 | 5.51; 5.56 |
| Text `V` without rounds, `b = 65`; `L` with `b = 8k` | 4; 5 | 3.08; 4.82 |
| Tree `V`, `b = 65` / `b = 4`: `w = 0`; `w = k` | 2; 3 | 1.28 / 1.79; 2.68 / 2.81 |
| Without undo: shifts, `k` = 8…32; ranges visited | 3; 4 | 2.92; 3.94 |
| `Q`: siblings' misses; `L`: line, siblings; lister shifts | 2; 2, 2; 3 | 1.96; 2.00, 2.02; 3.05 |

The factor `b + k + d` hides behind the constant `b`. The slope of the exact `V` from `k` to `2k` is 3.48 at 4, 4.45
at 48, 4.95 at 1000 and 5.00 at 10,000 for `w = 0`, and 4.13, 5.87, 5.99, 6.00 for `w = k`. The proof carries the
exponent. A fit at these sizes alone would give one power too few.

## 3. Lower bounds

### 3.1 For a named class only

- **Writing out every cover** costs `c` steps, up to `n²/4` on a line [P]. This says nothing about algorithms that do
  not write them out.
- **Covers stored as edits of single IDs**, each cover from any one other set, auxiliary sets allowed, cost order `n²`
  [P, C]. *Proof.* Let `m ≥ 4` be a power of two. Take `m` chains of `m` ops of one key. For each non-zero bit vector
  `y` join the chains `x` with `x·y` odd, by a binary tree of unrelated ops. Do this twice. An undo on each pair of
  joins gives `(m−1)²` covers with `n` and `E` of order `m²`. Two different masks differ on half the chains, so two
  covers differ in at least `m²/2` ops. A connected set of edits, walked twice, passes all `(m−1)²` covers, so it has
  order `m⁴` edits. ∎ A shared *union* is outside the class: it is linear on this family.
- **Asking only the index:** no superlinear bound is claimed. Repeating every old question is needed only if each
  one's failure must reach the caller. D119 asks for a right answer or an error, not for that.

### 3.2 For every algorithm, under a hypothesis

The proofs are in [lower-bounds.md](lower-bounds.md). Nothing in §4 and §5 rests on them. On a word RAM, randomized
algorithms allowed, for every `ε > 0`:

- **Theorem 6 [P, conditional; C].** Under the orthogonal vectors hypothesis (OV) no algorithm computes the sizes of
  all covers, or how many undos cover each op, in `O((n+E)^(2−ε))`. So no representation of covers, shared, persistent
  or compressed, gives today's tree state (`Counted.len`, `undone_by`) in near-linear time.
- **Theorem 7 [P, conditional; C, M].** Under (OV) the same holds for the final text of a history without any undo,
  for every rule that leaves each character between the two its author saw.
- **Theorem 8 [P, conditional; C].** With many keys, no algorithm tells which ops are undone in `O((n+E)^(4/3−ε))`, if
  the 3SUM or the APSP hypothesis holds.

## 4. What does better

### 4.1 One pass backwards

For 64 keys at a time keep one word per event. Go through the events backwards. At `v`: if `v` is a primary of a key
in the batch and its word has that key's bit, `v` is undone. If `v` is an effective undo, set the bit of its key. Then
OR the word into each parent's. Before this, find the effective controls by one pass backwards over the target lists.

**Theorem 9 [P, C].** This finds the undone ops in `n + g + s + (n+E)·⌈s/64⌉` units, with no index question and no
cover. Its scratch space is `8n` bytes for the words, which each batch clears, and two bits per event.

*Proof.* When `v` is read all its children are done. By induction its word has bit `K` iff some effective undo of `K`
has `v` in its past: such an undo is a child of `v` or lies above one. For a primary of `K` this is the definition of
undone. The first scan reads each event and each listed target once and collects the `s` keys; it runs also when there
is no undo. Each batch reads each event and each link once. ∎

*Assumed:* events are numbered in order of arrival, with parents and targets as numbers, and each primary and undo has
the number of its key at hand. Neither store has all of this. The text store numbers events, but keeps no key for a
stored undo: read it off the newest op of its cover, one step each. The tree names events by ID in ordered maps, so a
load would number them as they come: `n + E + g` map lookups in place of units, and 4 bytes for each of them until the
load ends. The same holds for Theorem 12.

An OR may count a path twice without harm. A sum may not, which is where Theorem 6 bites.

### 4.2 One move of a text's walker

Today a move between two versions shifts a control by a cascade through counts. The undone ops of the wanted version
can come from the pass of §4.1 instead.

**Theorem 10 [P, C].** Let the walker stand at one version and be wanted at another, both closed under parents, and
let the undone ops of both be known. Then *show* what is undone only in the first, *shift* the primary ops, and *hide*
what is undone only in the second, in this order. No step meets a state that the walker refuses. Each op shifts at
most once and flips at most once, and each delete has its ranges visited at most twice. Both other orders fail.

The proof is in [text-load.md](text-load.md). This speaks about one move. What it would take to bound a load is in §7.

### 4.3 The others

| Candidate | Bound | Broken by | Memory | A3, and an index that errs |
|---|---|---|---|---|
| One pass backwards | Theorems 9, 12 | many keys or undos: factors `s/64`, `U/64` | `8n` bytes | needs Q1; the index answers only for targets of `Revert`s |
| Share by (key, same parents) | one selection per group | distinct parents: three chains, all groups single | one map | skipped questions; a wrong representative spreads to its siblings |
| Persistent union, disjoint parts, else fall back | `O(n+E)` nodes per key | a diamond: two paths to one op | nodes | needs Q1 |
| Bit set per event | `(n+E)·⌈M_K/64⌉` per key | one key of `n` ops: quadratic | `n·M_K/8` bytes | needs Q1 |
| Compressed cover: runs of its key's list | `Σ` runs over the undos | two chains that arrive in turn: `M_K/2` runs each | the runs | needs Q1 to build without questions; the stored length still finds a wrong run |
| Undos that differ by little: edits from one parent or base | the edits | parity blocks: order `n²` edits, whatever the bases (§3.1) | the edits, or each chain of them | needs Q1; an error spreads along the chain |
| Compressed cover: rank on `h` chains | `O(h(n+E))` | an antichain, many keys | `O(n)` per chain | needs Q1 |

These concern covers alone. None says anything about the ranges of deletes in a text.

### 4.4 A tree's stored undo state, given back

The pass of §4.1 gives bits. A later live op needs more: reverting one of two undos of `x` leaves `x` undone, which a
bit cannot tell. So a load must end with the counts and the stored covers.

**Theorem 12 [P, C].** For a **tree** the events in order of arrival are enough to find every stored cover form and
the number of effective undos on each move: the undo state that a load leaves today. It takes one backward pass per 64
*undos*, no index question for a cover, and order

    (n + E)·⌈U/64⌉ + (n + E + g)·log n

steps on words of 64 bits, placement apart. This is an order. No constant is claimed.

*Proof.* Give each undo of a batch one bit, whatever its key. Go back from the newest of them to the oldest op of
their keys. At `v`, set the bit of `v` if it is in the batch, then OR its word into those of its parents. When `v` is
read, bit `j` says that `v` is `u_j` or in its past, by the induction of Theorem 9: a path towards the past never
comes back into the window. So the ops of the key of `u_j` that carry bit `j` are `C(u_j)`. An op's word, cut down to
the effective undos of its own key, has one bit for each of them that covers the op, so its population count adds to
the op's number. The sizes are the sums of the columns. The first op and the last op of a column are where its bit is
met first and last in the key's order.

*Cost.* A batch clears its words, reads each event and link once and each op of its keys a bounded number of times:
order `n + E`. Carry-save adders take the column sums in at most one step per word read, and leave them in at most two
words on each of order `log n` levels, so reading the sums costs order `log n` for each undo. The second term holds
these reads, the sorting, and the numbering by ordered maps (§4.1). ∎

[`restore.py`](restore.py) finds the forms and numbers of the tree of `literal.py` on 918 loads [C]. It counts events,
links, targets, words cleared, words read for ops and for column sums, and adders. It does not count sorting, map
lookups or the writing of the lists.

**Neither way is always the cheaper one [C].** For `m` moves of one intent and `m` sibling undos today asks order `m²`
questions and the pass takes order `m²/64` steps. On a line of `m` moves and `m` undos, of one intent or of `m`, today
asks `m` questions, because each undo takes over the cover of the one before or has one candidate. The pass still
takes order `m²/64`. So a load should take the pass only once its questions have cost as much as the pass would.

**Not for a text.** A text also stores `low`, the oldest op that an event reaches. For a delete that is the oldest op
whose characters it hides, known only once the delete is placed. A pass over the graph does not give it.

**What stays an error.** The pass does not replace the checks that keep a replica sound. A `Revert` of an undo outside
its past would pass it unseen [C]. So a load still refuses: an ID twice, a missing parent, a move of a reserved node
or of one not created earlier; a `Revert` with no targets, targets out of order, a target that is absent, no control,
not older, or outside its past (one index question for each target, `g` in all); an undo that covers nothing. The last
is found later than today: at the end of the load, with the undo's name. Two errors of a damaged store depend on
questions about covers. One can be kept by a lookup for each op, the other is given up (Q1 and
[signed-text.md](signed-text.md)).

## 5. Policies

### 5.1 Limits

*Admitted* is meant as in `5-sync.md`: the op enters the log and the load. Recorded, parked or held is less. The
*ledger past* of an op is everything reached over its parents and `auth_deps`. Take the class of rules that

1. decide each op when all its dependencies are decided, from the ops seen so far and a state fixed beforehand,
   without chance or clock;
2. never change a verdict, and refuse an op if a dependency was refused;
3. admit the same set in every order that delivers dependencies first;
4. are symmetric: swapping the IDs and own intents of two ops that are else equal and have the same dependencies, in
   the whole input, swaps their verdicts and changes no other.

**Theorem 11 [P, C].** For a rule with 1 to 3 the verdict on `x` depends on `x` and its ledger past alone. If it also
has 4, then of any number of ops that differ only in ID and own intent it admits all or none.

*Proof.* One order delivers the ledger past of `x`, then `x`, then the rest. The verdict on `x` is given when only
those are seen, it stays, and by 3 it is the verdict in every order. Let `x, y` be two such ops. They have the same
ledger past, which contains neither. In the order "past, `x`" the rule sees the image under the swap of the order
"past, `y`", so by 4 the verdicts agree. ∎

So a rule of this class that admits one plain undo of `m` ops admits any number `k` of siblings of it by the same
author, with `km` pairs. It bounds one op and never a load. Every premise is needed. A list of 100 IDs fixed
beforehand has 1 to 3, not 4, and bounds every load [C, control]. A budget on the running total has 1, 2 and 4, not 3:
it bounds a load and picks the winners by arrival [C, control]. A limit on who may write bounds the authors, not what
one of them forks. A limit on the past of an op is in the class: it bounds a line, not a fork.

A limit on the **stored set** leaves the class, since it may retract: "a target whose graph is over `f` is not
loaded". That is a function of the graph alone. Exact `c` costs too much to find (Theorem 6). `n`, `E`, `g` and `Σ M_K
U_K` are cheap, and they never fall when a graph grows. An `f` without that property can open a closed target again:
three roots have `2n − E = 6`, and with their join 5.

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
alone follows order `k⁴` links at `w = 0` [P, by (i) to (iii) for one round].

A therefore needs a stop at a memory budget, for trees as for texts, and **where it strikes, A has the fault of B**. A
stopped text cannot be shown, edited or exported as Markdown on that device, and later ops of it stay recorded without
a verdict. A stopped tree is worse. There is one for the repository, without it no document has a path and no op of
the tree can be judged, and today `open` loads it first, so the repository would not open at all. What should be left
then is Q2. Two things differ from B. The stop is local: a device with more memory still loads the target. And it is
no rule about the graph: a larger budget or a better loader ends it.

**B. A limit on the stored graph.** Everything is admitted and synced. A target over `f(n, E, g, Σ M_K U_K)`, with `f`
monotone, is not materialized. This does not fit together as it stands: to judge a later op of that target needs the
replica that B refuses to build. So its later ops stay recorded without a verdict, or judgment has to do without a
replica.

**C. Refusal at the door.** Before a server takes a delivery it asks the engine whether the target would still load
within its budget. This is the *Load interface* of the signed `docs/work/5-sync.md` (on `main`, read at `020fa674a`).
It is local, comes before anything is stored, and is no verdict on the op.

| | A | B | C |
|---|---|---|---|
| **A start** | open returns, the tree loads in steps, twice as today or once if shared | fast, or the target is closed | as today for what was taken before |
| **512 MB server, others' ops** | no bound: placement, texts and memory can pass any budget, so it needs the stop, and C before it takes ops | bounded, and any member can close a document, or the one tree, for all and for good, since a graph only grows | bounded; which siblings get in depends on order; the sender keeps the rest |
| **A user whose tree is over** | over the memory budget: what Q2 leaves, until the budget or the loader is better | no paths, no moves, no writes; no op can shrink the graph; only raw export | own store loads; the server lags behind |
| **Interrupted load** | pause keeps the words, the position and the walker in memory; a crash keeps the stored log and starts again | as today | as today |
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
today's way is the cheaper one, of order `n` (§4.4). So the load would start as today and change over only when the
pass has become the cheaper way. Loads that never get there stay as they were signed.

*What would be noticed less.* A covered move whose `ops` record is missing or not admitted, or whose own index row is
missing, would still stop the load with today's error, by one lookup for each op. Given up, in loads that change over:
the error when the index falsely says yes about a concurrent move with the same or a higher Lamport number, and the
error for a damaged row deeper in the index. No index answer enters a cover that the pass finds, so that cover is
right, also where today's would be wrong unseen, which D121 (3) accepts. But the bad row stays unnoticed until a live
op asks about it.

*Options.* (a) No change: loads stay as §2 says. (b) Trees, with the change-over and the lookup. Texts are no option
now: no pass is known that gives back what a text stores (§4.4).

*Recommended:* (b).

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
comparison starts anew, when the two meet again. It is no retry that anyone guarantees. Everything that needs a path
or a judgment of the tree waits: listing, moving, creating.

*Options.* (a) Nothing, with progress shown. (b) Raw export, and sending until a Limit ends the session. (c) Also
reading a document by its ID once its own text is loaded, marked "place not known yet".

*Recommended:* (c), read-only: no edit until the tree is there. A damaged store still stops everything as it does
today, and a load that waits must not look like one that failed.

*Cost of (c).* The engine has one more state, which every caller must handle, and a reader may see a text without its
place. For (b) and (c) sync gives no promise that a peer has all it was sent.

**No third question.** An earlier version asked whether sibling deletes may share their ranges in the walker. That
concerns memory alone (§7), changes no result and no signed text, and can wait for a work item on texts. Until then
the memory stop and the meter of C stand in for it.

## 6. The two code ideas

Neither touches `Q`, `V` or `L`. Neither lowers an exponent of §2.3. **Every clause of the condition holds for both**
[P, from the code]: Op v1, stored rows, results, errors and their order, the public surface and the A3 counters are
untouched.

- **(a) `e1b824c2a`: order a tree's listers once, in `settle`.** The lists are the same, since IDs are unique and
  nothing reads them before `settle`. For `k` undos and `k` full `Revert`s the live tree shifts `k²(k−1)/2` listers,
  as a load did before, and a load none [M].
- **(b) `425364e6b`: queue each text target once.** The visits are the same in the same order, since a repeat was
  skipped when popped. For `k` = 4 to 32 the last `Revert` queues `k(k−1) + 4k` controls [M], and at `k = 4` the old
  queue 52 where the new one has 28. A retreat of that `Revert` queues `2k` for `k² + 2k` entries [M].

Random histories with branches, late ops and reverts of reverts agree with the definitional tree and the reference
text [C]. Another model family reviewed both changes: no blocker, and three gaps in the tests, closed in `fe10bd28f`.
Eleven planted defects were caught.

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
   Counted: 1,088, 8,448 and 66,560 visits at `m` = 8, 16, 32, against 192, 768 and 3,072 by moves alone [C]. A stop
   inside a cascade also needs a record of the flips already made and the shifts already done, since the kernel
   changes the effect counts before the document shows it (`walker.rs`, `apply_control`). The way back must be
   charged. And a crash starts the load again, so a meter bounds one attempt, not their sum. The model has none of
   this.
3. **Equal lists of ranges, shared.** The siblings of §2.4 delete the same `m` characters, so they would hold one list
   of `m` ranges in place of `m` lists: memory of order `m` in place of `m²`. This bounds **no time**: the example
   above has one delete and one list. Nor does it bound all memory: if delete `i` has a parent of its own and removes
   the characters `i` to `m`, all lists differ. I know no bound below cubic for the time of a text with deletes.

## 8. Evidence

From this folder, each within a minute:

    gtimeout 55s python3 -B check.py     # first model, 1.5 s
    gtimeout 55s python3 -B verify.py    # second model, bounds, reductions, 19 controls, 4 s
    gtimeout 55s python3 -B restore.py   # Theorem 12 and the errors that stay, 4 controls, 2 s
    gtimeout 55s python3 -B moves.py     # Theorems 10 and 13, remark 2 of §7, 5 controls, 4 s
    gtimeout 100s python3 -B kernel.py   # the Rust kernels, 15 s, see its header

- [`model.py`](model.py) and [`check.py`](check.py) are the earlier run's. It counts by bit masks and cached costs.
  [`literal.py`](literal.py) follows the Rust functions event by event and tests its state against the definition.
- [`verify.py`](verify.py) compares both on 918 loads (102 histories, 3 orders, 3 list limits), tests the bounds of
  Theorems 1, 3, 9 and 10 and 300 random instances of each reduction, and gives the numbers that
  `crates/deve-crdt/tests` asserts: 997 questions, 754,272 and 1,780,920 links, 771,039 entries.
- [`kernel.py`](kernel.py) runs 1,908 loads through [`probe/`](probe): 12,402 counters equal those of `literal.py`, at
  the baseline and again with both commits of §6.
- A control plants one defect and must be caught by the check it names; the sound form must pass before and after. The
  planted defects include each counterexample of the review: both wrong orders of a move, a meter for each cascade,
  bits read off half-changed counts, a pass without the question about a `Revert`'s target, one bit for a count, a
  fixed list of IDs called symmetric, a coordinate that no `b` has, isolated vertices, the reads of the rounds left in
  the formula without rounds, a first scan that is not charged, a `Revert` over two intents, a measure that falls when
  the graph grows.

**Refuted on the way [R].** "The sizes certify a tree's load, and a tree always loads": two trees of the same sizes
place in linear and in quadratic time (second review). "The pass changes seven signed sentences and S1 §9 stays": it
misses the erratum, the strict probe of P2d and more (second review). An exact ceiling for Theorem 12 that left out
the reading of the column sums: 30 chained moves of one intent and 64 sibling undos pass it (second review). The `low`
of a text from the graph alone: insert `a`, append `b`, delete `b`, undo the delete (second review). A bound of order
`nρ` on range visits for cascades under a meter, and sharing equal lists as a bound on time (second review, §7). "No
admission limit can bound a load" without the premise of symmetry (§5.1). One bit per op as enough for what a load
must leave (§4.4). A meter for each cascade. Sizes added over parents: a diamond. A stack in the cascade, though every
control ends with the right bit.

**Debt.** *Serious:* no other model family has read the repaired Theorems 4 and 6 to 11 or the new 12 to 14. *Minor:*
the algorithms of §4 exist in Python only, and in the kernel the bits need a new precondition in `Walker::shift`; the
meter was run with one walker, not with rebuilds; the constant between `n⁴E/8` and the family is not settled;
placement and sequence costs are read from the code, not counted; the bytes of §2.4 are the kernel's own estimate and
leave out the allocator's overhead. *Not measured:* any time. *Open:* a bound below cubic for a text with deletes, and
the gap for many keys between Theorem 8 and Theorem 9.

**Prior work.** Move-op trees ([Kleppmann et al.](https://martin.kleppmann.com/papers/move-op.pdf)) and Xi's group
undo state no bound for lists of `Revert`s. Chain ranks are those of [Kritikakis and
Tollis](https://arxiv.org/abs/2404.17954).
