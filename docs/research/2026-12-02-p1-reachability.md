# P1: measuring the reachability index (2026-12-02)

Phase 2's P1 (`docs/work/2.md`) measures S1's candidate index for `ledger_past` and `replay_past` and applies S1's acceptance criterion to it.

**Status:** the method below was fixed and committed before any number was measured. The results section follows in a later commit.

## Method (fixed before the run)

### What is indexed

- **The ops.** Every admitted op, in an admission order. Rejected ops are excluded. Each op has:
  - its DAG: the repository, the tree, or one document;
  - its own-DAG `parents` and its `auth_deps`;
  - what the queries need: the grant it names, the document it writes, a revocation's named grant, an anchor's frontier.
- **Two indexes, each over the whole input:**
  - **L** answers `ledger_past`, over `parents ∪ auth_deps`;
  - **R** answers `replay_past`, over `parents` only.

  Each index has its own chains.

### Chain assignment

- **Candidates.** An op `v`'s candidates are its direct dependencies `d` (for the index's dependency set) that are still the tail of their chain.
- **Choice:**
  1. if a candidate is an own-DAG parent, only own-DAG parents are considered;
  2. among those, the candidate whose table has the most entries;
  3. ties go to the earliest admitted.

  `v` extends the chosen candidate's chain. With no candidate, `v` starts a new chain.
- **Why own-DAG parents first:** a document's or the tree's history then stays on its own chains, and a document op that names a new governance op does not take over the governance chain.
- **Chain count:** `k` = ops − extensions.

### The table and its two representations

**The table.** `T(v)[c]` is the largest position of chain `c` in the inclusive past of `v`, or −1 if there is none. By the prefix invariant, `g ∈ past(o)` holds exactly when some direct dependency `d` of `o` has `T(d)[chain(g)] ≥ pos(g)`.

**S, the shared representation: S1's candidate.**

- **Structure.** Each op stores a root of a persistent big-endian PATRICIA trie keyed by chain number, with the position as the value (Okasaki and Gill's integer maps). The trie's shape depends only on its key set, so tables of different ops share subtrees.
- **Own chain implicit.** `T(v)[chain(v)] = pos(v)` is not stored. A lookup of `v`'s own chain answers `pos(v)`, and an entry for `v`'s own chain inside its trie is ignored.
- **Building `v`'s trie.** Let `full(d)` be `d`'s trie plus `chain(d) ↦ pos(d)`.
  - If `v` extends the chain of `p`, `v`'s trie is `p`'s trie, merged with `full(d)` for every other dependency `d`, taking the maximum per chain.
  - A new chain's trie is the per-chain maximum of `full(d)` over all its dependencies.
  - The merge returns an input node unchanged wherever the result equals it, so a plain chain extension stores no node.
- **No hash-consing:** equal tries built separately are not merged.

**F, flat step rows: the baseline.** This is the representation Opus's check tested, and the one behind Codex's estimate of about 22 rows per op.

- At an op `v` on chain `c`, F stores a row `(c′, T(v)[c′])` for each `c′ ≠ c` where `T(v)[c′]` exceeds the value at the previous op on `c`.
- At a chain's first op, every `c′` with `T(v)[c′] ≥ 0` gets a row.
- A lookup takes the last row at or before `pos(v)`.

### Units

**Rows:**

- S: new leaves stored by the op;
- F: step rows.

**Bytes.** Logical bytes, without redb's page and B-tree overhead:

| Representation | Item | Bytes |
|---|---|---|
| S | per op: chain `u32`, position `u32`, root `u64` | 16 |
| S | per new leaf: node ID `u64`, chain `u32`, position `u32` | 16 |
| S | per new branch: node ID `u64`, prefix `u32`, branching bit `u32`, two child IDs `u64` | 32 |
| F | per op: chain `u32`, position `u32` | 8 |
| F | per row: `(chain, position, chain′, value)`, four `u32` | 16 |

A node or row counts once, at the op that first stores it. Nodes the merge allocates but no stored trie reaches are not counted.

**Criterion.** S1's criterion is applied to **S, summed over L and R**, the stricter reading:

- at most 4 rows per admitted op on average;
- at most 256 bytes per admitted op on average;
- the maximum is recorded.

Each index is also reported alone, and so is F, for comparison.

### Counters

Kept apart, as S1 requires:

- **Logical queries per admission.** The checks are simulated from B5:
  - grant membership, for every granted op;
  - the creating move's membership, for every document op;
  - revocations of the named grant, `O(d·r)`;
  - for an anchor, D36's order: `NotInPast` (`|F|·d` probes), then `NotAntichain` (`|F|²` probes), counted literally, without shortcuts;
  - `replay_past` membership of each `Revert` target.
- **Index accesses per query:**
  - S: trie nodes visited per probe, reported with `log₂ k`;
  - F: one row lookup per probe.
- **Build work per admission:** S's merge steps (node pairs visited) and F's entries compared, mean and maximum.

A3's historical re-validations are not modelled here.

### Inputs

**I0, the spike 2 stream.**

- The database after a diagnostic run of the plan's load: 4 people, 8 agents and 8 hot documents, with 10,000 cold documents, the five imports, 120 s of warm-up and a 30-minute window. It ran natively on this Mac, not in the D40 container.
- All logs are included: the tree, the repository, every document and the imports.
- **The admission order is not stored.** Each log keeps its own arrival order (`seq`), and the run's raw results carry no op IDs. The order is reconstructed in two ways, and both are reported:
  - **interleaved:** setup's ops first, then the run's. Within each phase, a seeded random choice among the logs whose next op is ready, keeping each log's `seq` order;
  - **log-blocked:** logs in key order, each in `seq` order, emitting unemitted dependencies first.
- **Representativeness.** The multi-parent rate is compared with B6's official 10.77% (3,225 of 29,941 interactive ops). A native run on 12 cores may fork less than the 2-CPU container.

**Adversarial inputs.** Spike 2 has no anchors and little cross-document `auth_deps`, so these inputs carry the criterion's hard cases. Except for I5 and I6, they are layered on I0's interleaved order.

| Input | Construction |
|---|---|
| I1, repository-wide anchors | At 25, 50, 75 and 100% of I0, an anchor whose frontier is every document's head and the tree's head. A grant follows each anchor as its child. The next op in every document then names that grant in `auth_deps` |
| I2, periodic anchors | An anchor every 10⁴ ops, frontier every head, each the child of the previous governance head. Most heads have not changed since the previous anchor, so the cost should follow the documents changed, not all documents |
| I3, concurrent anchors | At 50%, the governance DAG forks. Each branch gets a repository-wide anchor. A grant joins them, and every document's next op names the join |
| I4, cross-document `auth_deps` | 1% of document ops, drawn with a fixed seed, also name the current head of another random document |
| I5, a long governance chain | Synthetic: 10⁵ governance ops in a chain, and 8 documents typed in turn, each op naming the current governance head. Within the documents, forks of width 10, 100 and 1,000 are each followed by a join |
| I6, anchor scaling | Synthetic: anchors with `|F|` = 8, 64, 512, 4,096 and 10⁴ heads, measured for probes per anchor check |

**Recorded at prefixes of 10%, 20%, …, 100%:**

- `k`, and `k` per 10³ ops, against the number of ops with several children and with several dependencies;
- rows and bytes per op, mean and maximum, for each index and representation;
- accesses per query and build work per admission, mean and maximum.

### Correctness

- **Exhaustive, as Opus's check** (`2026-12-02-phase2-r4-design-review/reach_check.rs`):
  - for all DAGs of up to six vertices and every chain assignment, S's lookup must equal the dense table `T(v)[c]` for every `v` and `c`;
  - for seven vertices, the same with membership only.
- **Random histories:** histories of up to 64 ops, with both dependency kinds, checking L and R.
- **Mutants, each of which must fail:**
  - extending any chain's tail;
  - the last revoking position per chain;
  - a merge that keeps the base trie at an increase, without merging the other dependencies;
  - a merge that skips a subtree because the key sets are equal rather than the nodes.
- **Large inputs:** for 300 sampled ops per input, a breadth-first search computes the true past, and every chain's lookup is checked against it in both representations. Sampled membership queries, positive and negative, are checked the same way.
- **Where it runs:**
  - the heavy enumeration runs in the `p1` subcommand, and its output goes in the artifact;
  - `cargo test` runs four vertices exhaustively, the random histories and the mutants, with fixed seeds.

### If the criterion fails

The numbers go to the owner with S1's alternatives:

- a representation that costs more disk;
- a walk bounded per query, with an owner-accepted limit on A3;
- another design.

The metric is not changed after the numbers are seen.
