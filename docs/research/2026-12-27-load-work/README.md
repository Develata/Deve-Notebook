# The work of a load in forked histories (D114, part 3)

Baseline `1852f6e3d`. Status **plausible_but_unaccepted**: every proof here is a candidate until another model family
has checked it. This record replaces the partial one of the same name. It changes no decision.

Each claim carries one mark. **[P]** proved here (candidate). **[C]** checked on finite cases. **[M]** measured on the
real kernels. **[J]** conjectured. **[R]** refuted. *Conditional* after a mark: the reduction is proved, the hardness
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
5. **For undo that is reachable** [P]. One backward pass over the graph per 64 undone intents tells which ops are
   undone, without covers, counts or index questions about covers. One more per 64 undos gives back all that a load
   stores today. So a tree loads in order `n + g + (n+E)·⌈U/64⌉`, sorting and placement apart. With one kept walker
   the undo part of a text needs order `n` times the first pass. The deletes of a text are not covered by this: they
   can still need cubic work (§4.2).
6. **No admission limit of the natural kind can bound a load** [P]: one that never retracts, gives the same answer in
   every arrival order, and treats alike ops that differ only in ID and own intent. A rule outside that class can,
   such as a fixed list of IDs, or a budget that depends on arrival (§5.1).
7. **Recommended:** no limit, a cheaper load, and a load that can pause (§5, policy A). Both owner questions are
   answered there.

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

Work outside these units: a creation chain of depth `n` makes placement quadratic without any undo (`is_ancestor`
climbs), and inserting listers by ID shifts up to `g` times the number of `Revert`s, `k²(k−1)/2` in a family of `k`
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

**Theorem 13 [P, C, M].** Let `ρ` be the number of character ranges stored for all deletes. Today a text visits order
`n²ρ ≤ n⁴` of them, and a history of order `n` events and links, without undo, reaches that order.

*Proof.* Each shift of a delete visits each of its ranges (`count_targets`), and one move shifts it once. There are
order `n²` moves, since each event replays at most the ones before it once (Theorem 3), and order `n` ranges per
delete. For the family take an unrelated root, `m` inserts at the front of the line, `m` sibling deletes of all of
them, their join, then `m` turns between the join and the root. A record never spans two ops, so each delete has `m`
ranges and each turn visits `m²` of them: order `m³`. Then `m` rounds as in §2.3 replay all turns: order `m⁴`. ∎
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
| Text `V`, `w = 0`, `b = 65`, `k` = 12…48 | 5 | 4.11 |
| Text `V`, `w = 0`, `b = 4`, `k` = 8…32 | 5 | 4.54 |
| Text `V`, `w = k`, `b = 65`, `k` = 12…48 | 6 | 5.51 |
| Text `V`, `w = k`, `b = 4`, `k` = 8…32 | 6 | 5.56 |
| Text `V` without rounds, `b = 65` | 4 | 3.08 |
| `L` with `b = 8k` | 5 | 4.82 |
| Tree `V`, `w = 0`, `b = 65` / `b = 4` | 2 | 1.28 / 1.79 |
| Tree `V`, `w = k`, `b = 65` / `b = 4` | 3 | 2.68 / 2.81 |
| Shifts without undo, `k` = 8…32 | 3 | 2.92 |
| `Q`: siblings' misses; `L`: line, siblings | 2 | 1.96; 2.00, 2.02 |
| Lister shifts | 3 | 3.05 |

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

*Model.* A word RAM with words of `O(log N)` bits for inputs of size `N`, randomized algorithms allowed. IDs, counters
and body sizes grow with the input. The real format has fixed widths and caps, so these theorems speak about the
method at any scale, not about one binary.

**(OV)** Given sets `A, B` of `N` vectors in `{0,1}^d` with `d = ω(log N)`, no algorithm decides in time
`N^(2−ε)·poly(d)`, for any `ε > 0`, whether some `a ∈ A`, `b ∈ B` have `a·b = 0`. This is Hypothesis 4 for `k = 2` in
[Vassilevska Williams' survey](https://people.csail.mit.edu/virgi/eccentri.pdf). Its Theorem 3.1, due to R. Williams
(2005), derives it from the strong exponential time hypothesis (SETH).

*First steps for both reductions,* in time `O(Nd)`. Drop every coordinate that no `b` has. It is 0 in each product, so
the answer stays. If some `a` is then zero, the answer is yes. Else every `a` meets some `b`.

**Theorem 6 [P, conditional; C].** Under (OV) no algorithm computes the sizes of all covers, or how many undos cover
each op, in `O((n+E)^(2−ε))`, even with two parents per event.

*Proof.* After the first steps: one op of key 0 per `b`; one other op per coordinate `i`, over the `b` with `b_i = 1`;
one `Undo(0)` per `a`, over the coordinates with `a_i = 1`. "Over" a list means: join its ops two by two with fresh
unrelated ops until at most two are left, and take these as parents. No joins are shared, so nothing else gets into a
past. Then `C(u_a)` is the set of `b` with `a·b ≠ 0`. It is not empty, so the history is valid. An orthogonal pair
exists iff some size is below `N`, iff some count is below the size of `A`. A list of length `ℓ` costs fewer than `ℓ`
joins, so `n + E = O(Nd)`, and `(Nd)^(2−ε)` is `N^(2−ε)·poly(d)`. ∎

Borassi ([arXiv 1602.02129](https://arxiv.org/abs/1602.02129)) has a similar theorem for reachability counts in
acyclic graphs, from SETH. Nothing here rests on it. Consequence: **no** representation of covers, shared, persistent
or compressed, can give today's tree state (`Counted.len`, `undone_by`) in near-linear time. Theorem 12 pays that
price with the factor 1/64.

**Theorem 7 [P, conditional; C, M].** Under (OV) no algorithm computes the final text of a history without any undo in
`O((n+E)^(2−ε))`. This holds for any rule that leaves each character between the two its author saw.

*Proof.* After the first steps: a chain of inserts gives `N` characters of padding, each insert within the size of a
body. Each `b` inserts one character before the padding. Each coordinate, over the `b` with `b_i = 1`, inserts one
after it. Each `a`, over its coordinates, inserts one character at position `N`. Here a join of two ops is an insert
at position 0 with both as parents, followed by its deletion, and the delete is the output. Whoever has the delete in
its past has the insert too, so a join changes nobody's visible text. So `a` sees `t` characters of `B`, where `1 ≤ t
≤ N` counts the `b` it meets, then the padding, then the characters of coordinates. If `t < N`, its character lands
between the padding characters `N−t−1` and `N−t` (counted from 0). If `t = N`, it lands after the last character of
`B` it saw and before the padding. Of the characters left at the end only those of `A` go into these gaps. One pass
over the final text, of order `N` characters, reads off all `t`. Events and links are `O(Nd)`. ∎ The Rust kernel gives
the right `t` for 1,986 vectors in 400 such texts [M].

**Theorem 8 [P, conditional; C].** With many keys, no algorithm tells which ops are undone in `O((n+E)^(4/3−ε))`, if
the 3SUM or the APSP hypothesis holds for randomized algorithms.

*Proof.* The source is All-Edges Sparse Triangle: given a graph with `m` edges, tell for each edge whether it lies in
a triangle. By Corollary 3.9 of [Vassilevska Williams and Xu](https://arxiv.org/abs/2007.09318) it has no
`O(m^(4/3−ε))` algorithm under the Exact Triangle hypothesis, which either of the two implies, as they state (from
3SUM first by Pătraşcu, 2010). Their reduction is randomized.

Drop isolated vertices, so there are at most `2m`. For each edge and each of its two directions `(v, x)` make a key of
its own with two primaries, `f` and `f'`. Make ops `c_y` over the `f(x, y)` of the neighbours `x` of `y`, then `b_y`
over the `c` of the neighbours of `y`, then `a_v` over the `b` of the neighbours of `v`, joins as in Theorem 6. An
undo of the key of `(v, x)` has the parents `a_v` and `f'(v, x)`, so it covers something. Its past holds `f(v, x)` iff
there are `y ~ v` and `z ~ y` with `z = x`, that is iff `v, y, x` is a triangle. So `f(v, x)` is undone iff the edge
lies in a triangle. All lists together have length `O(m)`, so `n + E = O(m)`. ∎

Between `4/3` and the bound of Theorem 9 for many keys there is a gap.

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

### 4.2 The text

Three changes, each proved apart.

1. **Keep the walker.** Once more events have been replayed than have arrived, rebuild once more from the empty
   version and do not drop the walker until the load ends. Replay was at most `2n` by then and grows by `n` at most,
   so shifts are of order `n²` [P, C]. The fast path for an op on top of everything is off from then on, since it
   would leave the walker behind. I expect no ordinary load to get there [J].
2. **Sweep in place of the cascade.** When a move shifts a control, or a control arrives, find the undone ops of the
   wanted version by §4.1. Then *show* what is undone now and not there, *shift* the ops, and *hide* what is undone
   there and not now, in this order.
3. **Only when it pays.** Run today's cascades with one meter over the *whole load*. Each event first adds to an
   allowance the price of the sweeps it would take: one if its move shifts a control, two if it is a control, each at
   Theorem 9's bound for the graph so far. A cascade pays one unit per entry and per link. When a unit would go over
   the allowance, stop, drop all counts, and sweep from there on (Theorem 14).

**Theorem 10 [P, C].** With one walker from the empty version and change 2, a text load takes at most
`2n·(n + g + s + (n+E)·⌈s/64⌉)` units, `2n²` flips and `n²/2` shifts. With change 1 in its place all keep their order.

*Proof.* First the order. Let the walker stand at the version `P` and be wanted at `W`, both closed under parents,
with undone sets `U_P ⊆ P` and `U_W ⊆ W`. The walker cannot shift an undone op, retreat a character that a live delete
still hides, or flip an op that is absent. (1) Show `U_P∖U_W`: these are in `P`. The undone ops are now `U_P ∩ U_W ⊆
P∩W`. (2) Retreat `P∖W` from the newest back, advance `W∖P` from the oldest on. None of these is in `P∩W`, so none is
undone. A delete that hides a character `c` has `c` in its past. When `c` retreats, such a delete is not in `W`, else
`c` would be, so it has retreated already. When `c` advances, it is not in `P`, else `c` would be, and it is not back
yet. (3) Hide `U_W∖U_P`: these are in `W`, and present. Now ops and bits are those of `W`. Each shown, hidden or
shifted delete changes the count of its own exact targets, which are present, so the counts are right too.

A primary moves to the version of its parents and then finds its position. A control needs no position, so the walker
goes straight to its past with the control itself, in one sweep. The effect version holds every op that has arrived,
so there only steps (1) and (3) occur. So each event wants at most two versions, at Theorem 9's price and at most `n`
flips each. Before event `i` the walker shifts at most `i` events. Change 1 adds at most `3n` replayed events, each
with one version and at most `n` shifts. ∎

**Theorem 14 [P, C].** Let `A` be the sum of all allowances, at most the bound of Theorem 10 with change 1, and `q`
the price of one sweep of the whole graph. With change 3 the cascades and sweeps of a load cost at most `A + 4q`, and
a load whose cascades stay within the allowance runs exactly as today.

*Proof.* Up to the stop, at event `i`, the cascades cost at most the allowance of events `0` to `i`. From event `i` on
each event sweeps at most what it added. Only event `i` is in both sums, with at most `2q`. *Recovery:* a cascade
changes counts first and gives its flips to the sequence only when it is complete. So at a stop the sequence shows
exactly the version `P'` that the completed shifts lead to, and in the effect version either all events before `i` or
`i` too, while the counts belong to no version. One sweep at `P'`, and one for the effect version if `i` is a control
not yet applied there, give the bits that the sequence shows: at most `2q`. From them the move goes on as in Theorem
10. ∎

A meter for each cascade alone fails: `k` sibling undos of `k` ops, their join, then `k` turns cost `k` entries in
each cascade and order `k³` in all, where sweeps need order `k²` [C, control]. So does reading the bits off the counts
after a stop [C, control]. The suite stops 1,800 loads at random units, also inside a cascade [C]. At the end of the
load Theorem 12 gives the counts back, once for all events and once for the prepare version.

Both wrong orders fail on `x`, its undo, and an unrelated root: shifting first retreats the undone `x`, and hiding
before the shift, on the way back, hides an `x` that is absent [C, controls]. The suite checks every op, bit and count
of both versions after every event, on 150 histories with deletes and reverts.

For few keys and `E = O(n)` Theorem 10 is quadratic, which Theorem 7 says is right up to `n^(o(1))`. On the family of
§2.3 the units fall from degree 5 to 2 for `w = 0` and from 6 to 3 for `w = k`. With the product's limit of 64 and
covers of 65 ops, `w = 0`: 478,296, 6,763,824 and 115,031,136 links today at `k` = 8, 16, 32, against 11,234, 28,754
and 81,650 units [C]. A unit there is an event, a link, a key or a target, so the two columns are not the same
operation.

**What this leaves: the ranges of deletes.** Theorem 10 counts shifts, not the ranges that a shifted delete visits.
With a kept walker those are at most order `nρ`, and the family of Theorem 13 still needs `m³`. If deletes with the
same list of ranges share it, and a move changes each list once by the net number of its deletes that cross (after the
retreats of deletes and before those of inserts, the other way round on the advance), the bound is order `n·ρ' + n²`,
where `ρ'` counts the ranges of *distinct* lists. Then the family needs `m²`, in time and in memory. But if delete `i`
has a parent of its own and removes characters `i` to `m`, all lists differ, `ρ' = m(m+1)/2`, and the work is cubic
again [P, C: [`moves.py`](moves.py)]. So I know no quadratic bound for a text with deletes, shared or not.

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

All but the first still pay Theorem 6 if they must give counts.

### 4.4 Today's stored state, given back

The pass of §4.1 gives bits. A later live op needs more: reverting one of two undos of `x` leaves `x` undone, which a
bit cannot tell. So a load must end with the counts and the stored covers.

**Theorem 12 [P, C].** The events in order of arrival are enough to find every stored cover form, the number of
effective undos on each op, and the `low` of a text: exactly what a load leaves today. It takes one backward pass per
64 *undos*, at most `n + 2g + (6n+E)·⌈U/64⌉` word steps beside sorting and the stored lists themselves, 8 bytes per
event of scratch space, and no index question for a cover.

*Proof.* Give each undo of a batch one bit, whatever its key. Go back from the newest of them to the oldest op of
their keys. At `v`, set the bit of `v` if it is in the batch, then OR its word into those of its parents. When `v` is
read, bit `j` says that `v` is `u_j` or in its past, by the induction of Theorem 9: a path towards the past never
comes back into the window. So the ops of the key of `u_j` that carry bit `j` are `C(u_j)`. An op's word, cut down to
the effective undos of its own key, has one bit for each of them that covers the op, so its population count adds to
the op's number. The sizes are the sums of the columns, found with at most one carry-save adder step per word. The
first op, the last op and the least `low` of a column are where its bit is met first or last in the key's order. Each
primary is read a bounded number of times per batch. ∎

[`restore.py`](restore.py) finds the forms, numbers and `low` of `literal.py` on 918 loads [C]. For 12,000 moves and
12,000 sibling undos it takes 13,574,036 steps, where a load asks 144,011,999 questions today. For 20,000 ops in a
line with one undo per 4 intents it takes 78,910, twice `n + E`.

**What stays an error.** The pass does not replace the checks that keep a replica sound. A `Revert` of an undo outside
its past would pass it unseen [C]. So a load still refuses: an ID twice, a missing parent, a move of a reserved node
or of one not created earlier; a `Revert` with no targets, targets out of order, a target that is absent, no control,
not older, or outside its past (one index question for each target, `g` in all); an undo that covers nothing. Only the
last is found later than today: by the pass, at the end of the load, with the undo's name.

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
loaded". That is a function of the graph alone. Exact `c` is a poor `f`, by Theorem 6. `n`, `E`, `g` and `Σ M_K U_K`
are cheap, and they never fall when a graph grows. An `f` without that property can open a closed target again: three
roots have `2n − E = 6`, and with their join 5.

### 5.2 Three policies

**A. No limit, a cheaper load that can pause.** §4, first the tree. The load runs in steps of one event and its links,
holds one cut, and publishes nothing until done. Pausing without §4 does not work: in §2.3 the last single
`apply_admitted` call alone follows order `k⁴` links at `w = 0` [P, by (i) to (iii) for one round]. What A bounds, by
part:

| Part | Time | Memory | Needs shared ranges (Q3)? |
|---|---|---|---|
| Tree | `(6n+E)·⌈U/64⌉ + n + 2g`, beside placement | order `n + E + g` | no, it has none |
| Text, undo | order `n` times Theorem 9 | order `n + E + g` | no |
| Text, deletes | order `nρ`, cubic at worst; `nρ' + n²` if shared | `ρ`, or `ρ'` if shared: quadratic at worst either way | yes, for siblings that delete the same text. It is not enough for all |

A pause bounds how long one step holds the thread. It frees no memory. So A also needs a stop when a load passes its
memory budget. That stop is local, says "not loaded here" and is no verdict on any op.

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
| **512 MB server, others' ops** | bounded steps; tree quadratic at worst, text cubic through deletes; memory linear but for the ranges, so it needs the stop, or C | bounded, and any member can close a document, or the one tree, for all and for good, since a graph only grows | bounded; which siblings get in depends on order; the sender keeps the rest |
| **A user whose tree is over** | no such state: it loads, slowly | no paths, no moves, no writes; no op can shrink the graph; only raw export | own store loads; the server lags behind |
| **Interrupted load** | pause keeps the words, the position and the walker in memory; a crash keeps the stored log and starts again | as today | as today |
| **Meanwhile: read, write, export** | see Q2 | other targets as usual | reads as usual |
| **Changes** | A3 and P2c wording | an owner decision on a new, permanent state | nothing signed |

**Recommendation: A**, tree first, and C as `5-sync.md` already asks for it. For a tree the engine can answer C from
`n`, `E`, `g` and `U` at once (Theorem 12). For a text Theorem 10 alone cannot certify an answer. The budget has to
count the ranges visited, the peak memory of the walker, and the cold loads and wake-ups that the delivery sets off,
as `5-sync.md` says. If a bound is over the budget, a trial load with a meter for these decides before anything
irreversible. If that is over too, the answer is Limit. **Until A is built** the engine can only try:
apply the delivery to a scratch replica, count the units of §1, and answer Limit at the budget. A refusal then costs
up to the budget, again at each retry, and the memory of a second replica. The meter has to sit inside `propagate` and
`rebuild`, since one call can take order `k⁴`. The static bound `n⁴E/8` would refuse ordinary histories. I advise
against B. It turns a slow target into a closed one, by the act of one member.

### 5.3 The owner's questions

**Q1. May a load find what each old undo covers by a pass over the stored graph, in place of index questions?** This
is more than asking the index less. The owner signed the opposite for P2c: "membership by the index", "no past is ever
walked". The state after a load stays what it is (Theorem 12), and so do the errors of §4.4. These sentences would
change:

| Signed text | Today | With the pass |
|---|---|---|
| [`2.md`](../../work/2.md), the A3 counters | re-validation is "every op an exact past walk visits", except a cover "found again" (D114) | a load's pass over the stored graph is materialization, also for a cover found for the first time. It has its own counter |
| [`2-p2c.md`](../../work/2-p2c.md), "Where each check goes" | "no past is ever walked in the entry" | nor in a load, except by that pass |
| tree table, `EmptyUndo` | cover "placed by `past` (no `past_from`)"; empty fails "where the `ControlOp` is built" | placed by the pass; fails at the end of the load |
| "Membership", its D114 amendment, and signed item 1 | covers and targets by the index | targets by the index, covers by the pass |
| "The zero re-validation argument", steps 5, 6 and "What it does not run" | a probe per candidate, a walk per long cover | a probe per target, the pass |
| Tests, group B, and the stop rule | questions equal the candidates and targets; "never a walk" | questions equal the targets |
| *Texts only:* the text table's `EmptyUndo`; the postcondition's `stats()`, `internal_records`, `internal_base` and "after each step"; a load type like `TreeLoad` in the public API | the entry works event by event and equals `apply` after each | equal in text, undo state and continuation at the end of the load |

S1 §9 stays: it lets the entry "maintain undo state". A wrong index answer could then no longer widen a stored cover
in a load (D121, 3), and a load would no longer notice a damaged index row that only a cover would have met.
*Options:* (a) no change: loads stay as §2 says. (b) Trees only. (c) Trees and texts. *Recommended:* (b) now: six
amendments, one function in `TreeLoad`, no public change. (c) needs §4.2 as well and a spec of its own. Until the
owner has decided, nothing of §4 is built.

**Q2. Which least service must survive a load under way?** Today none: `open` loads the judging tree before it
returns. *Options:* (a) none, with progress shown. (b) What needs no replica: raw export and sending admitted frames
to peers. (c) Also reading a document by ID once its own text is loaded, marked "place not known yet". *Recommended:*
(c). All that needs paths or a judgment waits: listing, moving, creating, every edit, and taking frames from others. A
peer that sends gets Limit. As `5-sync.md` says, nothing is then acknowledged that is not recorded, and the peer asks
again later, so a Limit is a "not now" and never a receipt. A damaged store still stops everything as it does today: a
load that waits must not look like one that failed. The cost is a second state of the engine in every caller, and a
reader who sees a text without its place.

**Q3. May sibling deletes share their ranges in the walker?** Today each delete keeps its own: `m` deletes of the same
`m` separate characters hold about `12.8 m²` bytes, and Theorem 13 is the time. No result, stored byte or signed text
changes. Q3 is no condition for the tree half of A. For the text half it decides whether the plain case, many offline
devices that all delete one text, is quadratic or cubic in time, and linear or quadratic in memory. It does not bound
every history (§4.2). *Options:* (a) leave it, and rely on the memory stop. (b) Share equal lists. (c) One bit per
delete and range, about a hundredth of the bytes, the same order. *Recommended:* (b) as a part of the text's work
item, with the stop and C's meter beside it in any case, before a server loads others' texts.

## 6. The two code ideas

Neither touches `Q`, `V` or `L`. Neither lowers an exponent of §2.3.

| Clause | (a) order a tree's listers once, in `settle` | (b) queue each text target once |
|---|---|---|
| Op v1, stored rows | untouched | untouched |
| Results | same lists: IDs are unique, and nothing reads them before `settle` | same visits in the same order: a repeat was skipped when popped |
| Errors | targets are looked up in `check_revert` first; same reasons and events | the counts change in the same order |
| Public surface, A3 | none; `settle` counters unchanged | none; `control_edges` unchanged |
| Memory | same lists, no new field | a shorter heap |
| Gain | no shifts in place of up to `k²(k−1)/2` | `2k` pushes in place of `k² + k` |

**Every clause holds for both** [P, from the code]. (a) is `e1b824c2a`: for `k` = 6, 12, 24 the live tree shifts
`k²(k−1)/2` listers, as a load did before, and a load none [M]. (b) is `425364e6b`: for `k` = 4 to 32 the last
`Revert` queues `k(k−1) + 4k` controls [M]. Before, it queued every entry of a `Revert`'s list. The test pins that
number as `control_edges − 2k`, and the old queue put back gives it: 52 against 28 at `k = 4`. A retreat of that
`Revert`, which turns the lists on again, queues `2k` for `k² + 2k` entries [M]. Random histories with branches, late
ops and reverts of reverts agree with the definitional tree at three cuts and at the end, and with the reference text
after every event [C]. Six controls were caught by these tests: a load that never orders the lists, one that files in
place, a live tree that appends; the old queue, a repeat handled twice, a target queued only if it was effective. A
review of both changes by another model family found no blocker in them and three gaps in the tests, closed in a later
commit: the count of shifts on a 32-bit target, the retreat just named, and a load that sorts after every append.

## 7. Evidence

From this folder, each within a minute:

    gtimeout 55s python3 -B check.py     # first model, 1.5 s
    gtimeout 55s python3 -B verify.py    # second model, bounds, reductions, controls, 2.5 s
    gtimeout 55s python3 -B restore.py   # Theorem 12, the errors that stay, 5 s
    gtimeout 100s python3 -B kernel.py   # the Rust kernels, 14 s, see its header

- [`model.py`](model.py) and [`check.py`](check.py) are the earlier run's. It counts by bit masks and cached costs.
  [`literal.py`](literal.py) follows the Rust functions event by event and tests its state against the definition.
- [`verify.py`](verify.py) compares both on 918 loads (102 histories, 3 orders, 3 list limits), and tests the bounds
  of Theorems 1 and 3, Theorems 9 and 10, 300 random instances of each reduction, and the numbers that
  `crates/deve-crdt/tests` asserts: 997 questions, 754,272 and 1,780,920 links, 771,039 entries.
- [`kernel.py`](kernel.py) runs 1,908 loads through [`probe/`](probe): 12,402 counters equal those of `literal.py`, at
  the baseline and again with both commits of §6. It also reads 1,620 reachability counts off 400 final texts.
- Eleven negative controls, each caught by the check it names and passing again when restored: a cover with a hole
  taken for a prefix; a stack in place of the heap; only positive answers counted; a pass along one parent; a pass
  that counts reverted undos; the effect version in place of the prepare version; cover sizes added over parents; the
  closed form without rebuilds; an OV instance without one coordinate; padding one short; a running total called a
  function of the graph.

**Refuted on the way [R].** Padding of `N` characters in Theorem 7 fails for a vector that meets nothing. Sizes added
over parents fail on a diamond. A stack is wrong in the cascade even though every control ends with the right bit.

**Debt.** Serious: no other model family has read the proofs. Minor: Theorems 9 and 10 are not run in the kernel, and
the bits that replace counts need a new precondition in `Walker::shift`; the constant between `n⁴E/8` and the family
is not settled; placement and sequence costs are read from the code, not counted. Not measured: any time. [J]: many
keys cost more than `4/3` in fact.

**Prior work.** Move-op trees ([Kleppmann et al.](https://martin.kleppmann.com/papers/move-op.pdf)) and Xi's group
undo state no bound for lists of `Revert`s. Chain ranks are those of [Kritikakis and
Tollis](https://arxiv.org/abs/2404.17954).
