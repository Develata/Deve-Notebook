# What a load pays for undo, even with a single distinct cover

Partial research record at `1852f6e3d`. Status **plausible_but_unaccepted**.
The proofs below are candidates pending independent review. The finite
checks do not establish the asymptotics. No acceptance or policy change.
The randomized multi-order run, growth fits and product assessment were
interrupted. The [earlier study](../2026-12-26-d114-load-work.md) already
establishes the main counting argument for a family of distinct covers.
Here even identical covers of fixed length suffice.

## 1. Scope and units

Consider one successful load from empty, in any parent-first delivery
order, of one tree or one document. Fix a sound admitted rules-v1 DAG,
exact replies, distinct IDs and enough capacity. Use mathematical counters
before saturation. Let n be the number of events, E the number of parent
edges, G the number of explicit Revert targets, U the number of Undos,
M the number of primaries and c the number of covered (undo, primary)
pairs, including ineffective undos. Input also pays for payload bytes.
An authorized author can reuse an intent, use old bases, branch and list
controls within its authority. ID order and the receiver's delivery order
are separate parameters. No assumed control over other authors, the
index or its errors.

[Undo §§1–2](../../work/1b-undo.md) give the definition. Follow parents
only, excluding auth dependencies. For every undo u let C(u) be all
strictly ancestral moves (in text, inserts and deletes) with the target
(author, intent) key. There is no horizon in v1. Evaluate controls in
reverse topological order. A control is effective iff no effective Revert
names it. A primary is undone iff an effective undo covers it. This
recursion is unique since targets strictly precede their listers.
Equal covers do not merge identities. A later revert may name just one.

Count calls Q to ReplayPast, pops V for stored-cover recovery, shifts
(retreat or advance of one event), and propagation list entries L.
[IndexedReplayPast](../../../crates/deve-ledger/src/store/replay.rs)
has one frontier context per event. A question needs a candidate row,
possibly many parent and trie probes and a budgeted map build. Q is
neither physical I/O nor a time bound. A failed read takes precedence over
a kernel error. A3 separates materialization from historical judgments.
D114 exempts the local recovery of a **stored** undo from re-validation,
counting each followed edge separately. A new judgment cannot walk.

Storage of the cover payload on the pinned 64-bit build, excluding enum
and container overhead, is 32 bytes per listed tree ID up to eight,
otherwise a 96-byte counted record. Text uses four bytes per index up to
64, otherwise two indices and a length already in the record. G costs
two sets of 32-byte ID slots in the tree and four bytes per target in
text before slack. These figures exclude transient lists, queues, graph
storage, characters, spans, delete ranges and the index. They do not
bound peak memory.

## 2. Cost bounds and witnesses

**Candidate proof, selection.** At registration of u let a(u) be the
number of earlier primaries of its key. Let h(u) count those inherited
from the newest undo of the key if ancestral and readable without a
walk. Let b(u) indicate that this undo exists and is not a parent.
Newest means maximum (Lamport, ID) in the tree and last delivered in
text. In the [tree](../../../crates/deve-crdt/src/tree/moveop/cover.rs)

    Q = G + sum_u (a(u) - h(u) + b(u)) <= G + sum_K M_K U_K + U.

Each other primary gets one question, even a parent. Text subtracts
each would-be call below its usable critical prefix, including those
for Revert targets. It still traverses the intent chain. A long cover
is an initial segment through its last member exactly when that
segment has the stored length, by inclusion. A late tree move can
break the equality. Later text events never enter that segment.
For k same-key independent primaries and k undos of the first alone,
c=k yet Q=k²+k−1 in both kernels with a separate unrelated root
delivered first. Thus c alone misses negative answers.

**Candidate proof, tree.** TreeLoad finishes once. Reverse settlement
examines at most G lister entries. Complete counted covers use endpoint
increments and a suffix sweep per affected key. Every effective long
incomplete cover costs one walk of at most E pops plus a filter through
its newest move. It pushes all parents of each reached vertex strictly
above its Lamport floor once, including links below that floor. Thus
V ≤ U E. For the nested family below exactly floor(k/2) undos survive
and each makes b+k+d pops. Tree placement and sorted-vector costs are
separate. A depth-n creation chain takes quadratic parent lookups.
Inserting moves by timestamp can shift O(n²) slots. Inserting reverse
listers by ID can shift O(nG) slots. For k undos followed by k reverts
each listing all k, descending lister IDs give k²(k−1)/2 such shifts.
This is an order witness, without assuming chosen signed IDs.

**Measured elsewhere.** The [P6 study](../../work/2-p6-9-results.md#a-full-run-of-the-d114-study)
at `6fb684615` reports 15,854.314 ms for the text fork and 61,309.908 ms
for the tree fork at m=12,000 primaries followed by u=12,000 siblings.
There is no time breakdown. The following is a source-derived accounting.

**Candidate proof, siblings.** Tree Q=mu+u−1, versus m for a line
with m>8. Text Q=u−1 versus zero. In text the first control rebuilds
the primary sequence. A following sibling retreats the last undo and
applies its own against the original base. The effect version adds
another undo but only the first changes visibility. So for m>64,

    text fork L = (3u−1)m = 431,988,000
    preparation primary flips = (2u−1)m = 287,988,000
    effect primary flips = m,  V = 0.

There are u fresh chain scans and u−1 complete reconstructions.
For the one-scalar inserts each preparation flip updates a walker record
through lookup and sequence maintenance. The growing frontier is also
filtered and copied each time. In a line L=2mu, with only m preparation
flips and m effect flips. The extra record changes and frontier work
explain why the question count alone is uninformative. No attribution
of a fraction of elapsed time to a specific loop was measured.

**Candidate proof, general text bound.** In one [cascade](../../../crates/deve-crdt/src/text/egwalker/control.rs)
each control contributes at most once. The max heap processes every
lister before its targets and groups duplicate indices. A move shifts
each event of the symmetric difference once by the two-sided merged
flags in [diff](../../../crates/deve-crdt/src/text/egwalker/walker.rs).
At i prior events there is at most one rebuild of i events, each with
a move and at most one direct propagation, plus one incoming move and
two direct propagations. Hence at most i²+2i+2 propagations. Thus

    L <= (c+G) sum_{i<n} (i²+2i+2)
    V <= E sum_{i<n} i(i²+2i+2).

A read expands a reached vertex once, filtering links below the oldest
covered delivery index before pushing. Each other link costs one pop.
There are O(n²) moves, O(n³) shifts and O(n⁴) stored undo reads.
Ordering, set operations, scans of the intent between ends, character
and delete-range processing cost extra. These are bounds on the
specified work units, not on every instruction of opening a store.

### A single group of identical covers

**Candidate proof.** Take integers k≥2, b≥65. Deliver an isolated
same-key insert z, then an independent chain of b inserts of that key
starting at a. Extend the latter with k unrelated inserts. Optionally
replace the first extension edge by two width-w layers, every vertex
naming the preceding layer, the first extension naming all of the
second. Set d=0 for w=0 and d=w²+2w−1 otherwise. Append k sibling
undos of the key with the extension tip as sole parent. They all miss
z, have the same incomplete cover and have no nonempty usable critical
prefix. Every read costs b+k+d pops.

Revert i names undo i and, for i>1, revert i−1, using exactly those
parents. Extend the two tips z and revert k alternately by k inserts,
starting on z. Repeat k rounds of a primary joining both heads followed
by a primary fork from a. All inserts are one scalar at zero. For the
tree take new nodes under ROOT. All named controls are in the past.
Give otherwise identical operations distinct non-target intents.

    n = b+6k+1+2w, E = b+8k−2+d, G = 2k−1, c = bk
    Q = k(b+4)−2, S = k+k(k+1)/2, δ = k mod 2
    B = k(2k+1+δ), R = (k+2+B)S + 2k²
    V = (b+k+d)R, L = b(R+2k) + k²(k+2+B).

Indeed each shift of revert i with later listers absent switches all
first i undos by induction down the chain of single listers.
Crossing between no controls and all controls thus reads S stored
covers and visits sum(2i−1)=k² revert targets. Initially the siblings
retreat k−1 times, the first revert retreats one and advances one,
and each following revert advances one. The two live propagations
per revert give 2S reads including those shifts. The k alternations
each add S. Each join takes the fast path and clears. Each fork
excludes z and forces replay from zero. Rebuild j repeats the 2k
initial shifts and S direct reads, then k alternating crossings,
δ for the first join, two per older fork and one for the final move
to a. It adds 2k+(k+δ+2j)S reads. Summing gives R, with B complete
crossings overall. The 2k fresh contributions are not stored reads.

Therefore even **c=65k** permits order n⁴E visits. In k this is
degree five with w=0 and six with w=k in the graph model. Without
join/fork rounds the read count is (k+2)S, one power lower. Taking
b proportional to k also attains fifth degree in L. The tree does
not repeat those cascades. These families apply within capacity.
The 1 MiB v1 body cap bounds fan-in and the text store has strict
u32 limits on events, characters and parent links. The dense scaling
is not an unbounded wire-format claim.

## 3. Alternatives considered

**Candidate proofs, exact answers on sound input.** Fix one DAG.

* Share by (key, exact parent set). Equal parents give equal closures
  in every order. Charge only the first representative's selection
  questions, plus all Revert questions. A map to representatives can
  use O(n+E) space, full cached lists up to c entries. All-distinct
  groups defeat sharing. It does not eliminate text shifts or list
  propagation. No new judgment walk, but omitting a probe changes P2c.
  A wrong representative can affect every sibling.
* For each targeted key K propagate the union of parent masks plus
  the vertex's own bit if a matching primary. Induction gives inclusive
  ancestry, hence the strict cover at every undo. With word size W
  and a_K=ceil(M_K/W), charge (n+E) sum a_K word units and n max a_K
  words of scratch processing one key at a time. One primary and one
  undo per key on a line already cost quadratic units. An overlap at
  a join rules out adding parent cardinalities.
* Store each mask as the largest single parent's mask plus individual
  additions. The same sweep constructs it. Add the number of recorded
  differences to work and space, and charge the chain of patches on
  each reconstruction. Even choosing other bases need not help.
* A positive special case uses h disjoint same-key chains covering
  targeted primaries. Propagate one maximum reachable rank per chain
  by taking maxima over parents and the vertex itself. A reachable
  rank includes every smaller rank. A suffix sweep of effective cuts
  counts undos per primary. This takes O(h(n+E)) rank operations and
  O(n) scratch streaming columns, plus chain construction and any
  expanded output. Greedy direct-edge chains suffice for correctness,
  not minimum width. A wide antichain or many keys defeat the bound.

The three offline graph variants replace cover probes and would require
a P2c/A3 decision for initial cover construction. The stored-cover
exception alone does not authorize that. They avoid erroneous index
answers for those probes but also miss their failures. If the same
error is required for **every** independently fallible membership
source, suppressing a question on the sibling trace cannot work.
Make the omitted pair alone return an error. All remaining observations
are identical but the old entry stops. This argument is conditional,
not a lower bound for every sound-graph algorithm. D121 accepts a
different limitation for silently incorrect answers.

**Candidate lower bound for explicit single-base patches.** Let m≥4
be a power of two. Make two blocks, each m columns of m same-key
primaries in chains. For every nonzero binary vector y of log₂ m bits
join the columns x whose dot product with y is odd, using a binary
tree of unrelated primaries. Each block costs O(m²) vertices and edges.
Each pair of rows, one per block, gives one undo of their two tips.
A nonzero mask selects half the columns by pairing vectors differing
at a set bit. Two distinct masks differ on half by applying this
argument to their XOR. Thus (m−1)² distinct covers of size m² have
pairwise distance at least m²/2, with n and E of order m². Even
auxiliary bases cannot make a connected representation by single-ID
edits subquadratic. Traverse a spanning tree twice. Between first
visits to different terminal covers pay at least their Hamming distance.
This proves a quadratic lower bound for that class. Sharing unions
of several sets is outside the proof.

**Prior work checked.** [Kritikakis and Tollis §4.1](https://arxiv.org/pdf/2404.17954#page=20)
use a chain endpoint for DAG queries. Our rank order is reversed and
the column argument above needs only chains of the selected primaries.
[Italiano](https://doi.org/10.1016/0304-3975(86)90098-8) treats a fixed
vertex set with arc insertions and path searches in quadratic space.
One can preallocate the vertices of a finite cut. That guarantee does
not bound version crossings. [Gentle and Kleppmann §3.7](https://arxiv.org/pdf/2409.14252#page=9)
count a single replay with logarithmic moves, hypotheses violated by
repeated rebuilds and cascades. [Move-op Fig. 4](https://martin.kleppmann.com/papers/move-op.pdf#page=5)
reorders moves by timestamp. Its rollback and [Xi's group undo](https://xi-editor.io/docs/rope_science_09.html)
supply no complexity theorem for these explicit Revert lists.

## 4–5. Decision boundary, still open

The same-parent example rules out c alone as a load bound. Limiting
a running total at admission can pick different winners by delivery
order. If every sibling is individually admissible from its past, a
past-only predicate must admit their union, however wide. B5 §A.7
already limits order agreement to within existing capacities. Its
stage 12 is text-only. A held dependency can hold descendants even
across targets. A recorded rejection instead rejects dependents.
Freezing the one tree would impede repository-wide namespace changes,
even if independent documents could still be served at admitted cuts.

My provisional preference is interruptible, resumable materialization
without changing admission. It needs progress within a single cascade,
a pinned cut, no partial publication, explicit retry and resource
accounting. An actual quantum, durable progress policy, comparisons
with graph-wide limits and owner decisions remain open. No signed
change or server readiness is implied.

## Finite evidence

[histories.py](histories.py) and [model.py](model.py) count control
work. They use closure masks, an independent per-undo DFS, reverse
effectiveness, a critical stack, a two-sided diff and cached transition
costs charged with multiplicity. For small examples a literal heap
checks the changes. They do not implement rendering or the disk index.
One smoke run gave the following selected outputs.

| Family | n | E | c | Tree Q | Tree V | Text Q | Text V | Text L |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Line 70,40 | 110 | 109 | 2800 | 70 | 0 | 0 | 0 | 5600 |
| Fork 70,40 | 110 | 109 | 2800 | 2839 | 0 | 39 | 0 | 8330 |
| Three chains k=9 extended | 155 | 190 | 648 | 997 | 288 | 997 | 754272 | 771039 |
| One group k=9 | 120 | 135 | 585 | 619 | 296 | 619 | 775224 | 697581 |
| One group k=w=9 | 138 | 233 | 585 | 619 | 688 | 619 | 1801872 | 697581 |

The full suite, fitted exponents and negative controls are outstanding.
