# P1: measuring the reachability index (2026-12-02)

> Historical record. For current scope and status see [work/2-s1.md](../work/2-s1.md).

Phase 2's P1 (`docs/work/2.md`) measures S1's candidate index for `ledger_past` and `replay_past` and applies S1's acceptance criterion to it.

**Status:** the method was fixed and committed (`408dd3735`) before any number was measured. The results are same-model, mechanical checks. They go to a cross-model review together with S1, and settle nothing on their own.

## Results (2026-12-02)

**The shared representation S passes S1's criterion on the stream as specified,** on every input and under both chain policies.

- **The criterion's numbers:** at most 0.51 rows and 124 bytes per op, on average over L and R together, against limits of 4 and 256.
  - These are logical bytes. The size stored in redb, with its row and page overhead, was not measured.
  - The margin, about 2×, is of the same order as that overhead.
- **Concurrent documents exceed the bound.** The stream passes because sequential histories sit near the 32-byte floor. Measured alone, the two concurrency-heavy documents of spike 2 cost 375 and 274 bytes per op, and hold 28% of the ops.
- **The flat representation F fails by two orders of magnitude:** 174 to 1,250 rows per op.
- **Checking a repository-wide anchor** literally, by the plan's `O(|F|·d + |F|²)`, costs about 7.7 × 10⁸ trie node reads under the method's chain policy, and 1.5 × 10⁸ under the own-DAG variant.

Each point follows, then the deviations from the method.

### Inputs and provenance (verified)

- **The spike 2 run** was diagnostic, run natively on this Mac with the plan's load and parameters. Its binary was built at `5f2a333e8` with a clean tree; the run ID was `18ed69b19b46fac0-77911`.
  - Its report's correctness check passed: 641,676 ops admitted, none rejected or parked.
  - **Representative of B6's official run:**

    | Run | Interactive ops sent | Several parents | Stale parents |
    |---|---|---|---|
    | This run | 29,941 | 3,251 (10.86%) | 22.19% |
    | B6 official | 29,941 | 3,225 (10.77%) | 21.27% |

  - **The database:** 1,108,076 admitted ops, 466,400 of them from setup.
  - **No `Revert`:** this run made 3 undos and no redos, so it has no `Revert` op.
  - **The inputs cannot be regenerated.** Spike 2's DAG depends on timing, so another run gives a different DAG. The files, kept locally under `target/p1/` and not committed (3.2 GB), have these SHA-256 digests:

    | File | SHA-256 |
    |---|---|
    | `spike2.redb` | `747502acf55d7b41cf5484269db0f8083f7f2cb07945203789b53c4a3ae9afc1` |
    | `setup.redb` | `680f230d3021a31a348c3c7794134aaaec98ea564175c502db10acce85acbe70` |
    | `imports.frames` | `49e024512e9da019167a7b22c03dcaafa2bade21d3f6053c175887104fb312d7` |

    The frame file's digest equals B6's official one, so setup is the same.
- **The measurement** was built at `d655e3de7` with `DEVE_BUILD_COMMIT` set. It ran as `p1 --db … --setup … --out … --n7`, taking 411 s with a peak RSS of 1.16 GB (the prototype's, not a store's).
  - The artifact is `2026-12-02-p1-reachability.json`.
  - A first run at `1632da94b` gave identical numbers apart from timings.

### Correctness (verified)

All checks agree with the bitmask reference, with 0 failures:

| Check | Coverage |
|---|---|
| Exhaustive, every query | All DAGs of up to 5 vertices and every chain assignment: 14,528 assignments at 5 vertices; tables, membership, every revocation set, every anchor frontier, both anchor checks |
| Exhaustive, table and membership | 6 vertices: 1,244,160 assignments. 7 vertices: 232,882,176 assignments, with 7.05 × 10⁹ table entries and 1.14 × 10¹⁰ memberships. The assignment counts equal Opus's (`n7.log`) |
| Random histories | 20,000 histories of up to 64 ops with both dependency kinds, L and R, each by the policy and at random: 6.1 × 10⁷ table entries, 1.1 × 10⁸ memberships, 8.5 × 10⁷ revocation and 8.5 × 10⁷ anchor checks |
| Large inputs | 300 sampled ops per spike 2 input and I5, against a walk of the true past: S's entry for every chain, with the prefix invariant, in both indexes, and 64 memberships each |

**Every mutant is caught:**

| Mutant | Failures (exhaustive, 5 vertices) | Failures (random) |
|---|---|---|
| Extending any chain's tail | 313,357 | 1,554,536 |
| The last revoking position | 26,616 | 151,721 |
| Keeping the base trie at an increase | 52,812 | 1,124,974 |
| Skipping equal branch regions | 103 | 274,302 |
| The entry scan without its same-chain check | 29,060 | 2,025 |

### Storage

**S and F, summed over L and R, under the method's policy.** Means are per admitted op.

| Input | Ops | Chains (L) | S rows, mean (max) | S bytes, mean (max) | F rows, mean (max) |
|---|---|---|---|---|---|
| I0, interleaved | 1,108,076 | 30,334 | 0.31 (6) | 118.7 (1,312) | 231 (23,602) |
| I0, log-blocked | 1,108,076 | 30,334 | 0.31 (6) | 114.9 (1,280) | 174 (23,603) |
| I1, repository-wide anchors | 1,108,084 | 30,335 | 0.32 (10,009) | 119.5 (504,144) | 424 (37,633) |
| I2, periodic anchors | 1,108,186 | 30,335 | 0.32 (658) | 119.4 (34,112) | 231 (23,602) |
| I3, concurrent anchors | 1,108,079 | 30,318 | 0.32 (10,017) | 119.9 (561,616) | 336 (37,613) |
| I4, cross-document | 1,108,076 | 29,912 | 0.32 (7) | 123.1 (63,600) | 296 (29,405) |
| I5, long governance chain | 201,119 | 1,117 | 0.51 (1,998) | 67.9 (96,352) | 1.7 (1,998) |
| I6, anchor over 10⁴ documents | 40,002 | 10,000 | 0.50 (9,999) | 99.7 (479,952) | 1,250 (9,999) |

- **Under the own-DAG policy:**
  - S's means move by at most 3 bytes on the spike 2 inputs and I5; on I6 they fall from 100 to 56;
  - F falls to 174 rows on I0 and I2, 195–401 on I1, I3 and I4, and 0.75 on I6.
- **Per index:** S on I0 interleaved is 61.2 bytes per op for L and 57.5 for R.
- **Where S's bytes go:**
  - A plain extension stores only its 16-byte record per index.
  - A changed entry costs one leaf and copies the path above it.
    - **The worst case** is `⌈log₂ k⌉` branches of 32 bytes: 15 branches, or 496 bytes, at `k ≈ 3 × 10⁴`.
    - **Measured on C2:** 1.21 new leaves per op and 10.1 new branches. That is 8.4 branches, about 285 bytes, per changed entry.
  - So S's cost follows merges and new chains, not history length.

**Per window and per document (I0, interleaved).**

- **Means per tenth of the stream:** 61, 145, 218, 204, 101, 81, 78, 112, 155 and 32 bytes per op. In the log-blocked order, one window reaches 380.
- **By document:**

  | Document | Ops | Several parents | S bytes per op | F rows per op |
  |---|---|---|---|---|
  | Document | Ops | Several parents | S bytes per op, method / own-DAG | F rows per op, method / own-DAG |
  |---|---|---|---|---|
  | C2 (hot, 3 agents) | 166,392 | 91,530 | 375 / 375 | 838 / 838 |
  | C1 (import, 2 agents) | 146,075 | 56,450 | 274 / 273 | 621 / 366 |
  | Next highest | 6,913 | 938 | 124 / 124 | 29 / 29 |

  The two documents are identified by their op counts: C2's 160,700 trace events plus the run's edits, and C1's 146,075 events.
  - Under the own-DAG policy, they are the only documents over 256 bytes per op.
  - Under the method's policy, 17 documents are over 256, holding 312,482 ops.
- **No input sustains forks and merges on a wide document beyond these two traces.** I5 has three one-off forks; its forked document costs 202–251 bytes per op. A more concurrent document than C2 was not measured, and would be expected to exceed 256.

**Why F fails (inferred from the per-document and window numbers):**

- F copies the whole table at each chain start.
- In C1 and C2, short concurrent branches start chains all the time, and each new chain's table holds every chain of the document's history: up to 23,604 entries.
- This is the "chains are never retired" risk in S1, at full force. Codex's estimate of about 22 rows per op is far below it.

### Chains

- **The ledger index:** 30,334 chains on I0 (30,340 under the own-DAG policy), 27.4 per 10³ ops overall.
  - They are made in bursts. In the log-blocked order: 67 per 10³ ops in the first tenth and 71 in the fourth, against 0 to 5 in the last three tenths.
  - Against them, 150,447 ops have several own-DAG parents and 150,515 have several children. Several dependencies in L is nearly every op, so own-DAG parents are the comparable count.
- **The replay index:** 30,340 chains.
- **Where the chains come from (inferred):** a merge can extend one of its parents' chains, so the chains come from fork children and from each document's first op. About 10⁴ of them are the documents' first ops.

### Queries

- **Logical queries per admission:** at most 4 (grant, revocation, creating move, or an anchor's two checks); 2.99 on average.
- **Grant and creating-move membership:** 1.0 probes on average and 2 at most.
- **Trie node reads per probe:**
  - per query, averaged over its probes: at most 16, and 1.4 to 12.7 on average;
  - the bound is structural: a PATRICIA path over keys below `k` has at most `⌈log₂ k⌉ + 1` nodes, 16 at `k = 30,340`;
  - so a probe costs `O(log k)`, and membership costs `O(d · log k)`.
- **Not exercised on the large inputs:**
  - **revocations:** every query found `r = 0`, because no admitted op names a revoked grant;
  - **`Revert` targets:** there are none in this run;
  - **a tree `Move`'s `replay_past` queries:** not modelled.

  R's query cost is therefore unmeasured. Only its storage and its agreement with the search are.

### Anchors

**Scaling (I6).** One anchor over `|F|` document heads, with `d = |F| + 1` dependencies. Trie node reads cover all three checks.

| `\|F\|` | `NotInPast` probes | `NotAntichain`, literal lookups | Entry scan, method policy | Entry scan, own-DAG | Node reads, method / own-DAG | Seconds, method / own-DAG |
|---|---|---|---|---|---|---|
| 8 | 44 | 56 | 28 | 16 | 154 / 84 | < 0.001 |
| 64 | 2,144 | 4,032 | 2,016 | 128 | 18,606 / 6,048 | < 0.001 |
| 512 | 131,840 | 261,632 | 130,816 | 1,024 | 1.6 × 10⁶ / 3.9 × 10⁵ | 0.005 / 0.001 |
| 4,096 | 8.4 × 10⁶ | 1.7 × 10⁷ | 8.4 × 10⁶ | 8,192 | 1.3 × 10⁸ / 2.5 × 10⁷ | 0.37 / 0.03 |
| 10⁴ | 5.0 × 10⁷ | 1.0 × 10⁸ | 5.0 × 10⁷ | 20,000 | 8.3 × 10⁸ / 1.5 × 10⁸ | 2.4 / 0.20 |

- **On spike 2,** a repository-wide anchor (`|F|` = 10,009 to 10,019) costs:
  - under the own-DAG policy, 1.5 × 10⁸ node reads (0.24–0.25 s here), with an entry scan of 3.0–4.6 × 10⁴ entries;
  - under the method's policy, 7.7 × 10⁸ (2.4–2.5 s), with an entry scan of 2.6 × 10⁷ entries.

  These are in-memory times. A disk store pays a page access per node read, so they understate.
- **Which anchors were checked:**
  - In I1 only the first anchor is repository-wide. Ops naming the post-anchor grant cover the old heads, so the later frontiers have 18, 5 and 3 ops.
  - In I2 the literal checks ran for 16 of 110 anchors under the method's policy, and 17 under own-DAG, within the per-input budget. Under own-DAG, the entry scan ran for all of them.
- **The entry scan** is checked against the reference exhaustively and at random (Correctness), and its mutant is caught.
  - It costs the sum of the frontier's table sizes, not `|F|²`.
  - `NotInPast` has a similar shortcut that was not measured: a frontier op that is itself a dependency is in the past without a probe.

### Build work

The merge steps per admission in L are a mean of 10–24, and at most 167 on I0.

At a repository-wide anchor (I1, I2, I3):

| Policy | Merge steps at the anchor |
|---|---|
| Own-DAG | 2.4–3.9 × 10⁵ |
| Method | 9.5–9.7 × 10⁷ |

Under the method's policy, a document's first op can extend the tree's chain. The tree's history then breaks into many chains, every document's table grows with the number of documents, and an anchor merges about 10⁴ tables of about 10⁴ entries each.

### For S1 and the owner

- **S meets the criterion as written.** The headroom depends on the share of concurrent documents:
  - a stream made only of C2-like documents would cost about 375 bytes per op;
  - the owner read the bound as an average over the whole stream (D44, 2026-12-02), so these documents do not fail the index alone. The metric here is unchanged.
- **The chain policy should allow only own-DAG parents** (proposal):
  - it costs 6 extra chains on 1.1 × 10⁶ ops;
  - it keeps S's storage the same;
  - it cuts the anchor's merge work about 400-fold and its check about 5-fold.
- **For `NotAntichain`, use the entry scan rather than the literal `|F|²` check** (proposal). Even then, `NotInPast` keeps a repository-wide anchor at about 5 × 10⁷ probes unless the dependency shortcut is used.
- **Lower bytes per changed entry** would need a wider node or per-document chain numbering. Both are untested here.
- **F is not viable.**

### Deviations from the fixed method

| Deviation | Why |
|---|---|
| **A second chain policy (own-DAG only),** reported beside the method's | It was added after the quick synthetic run showed the method's policy breaking the tree into many chains. The method's policy stays the primary result |
| **A per-input budget of 8 × 10⁸ lookups for the literal anchor checks** | Running them literally for all of I2's 110 anchors would take about 10¹⁰ lookups. Anchors beyond the budget record the formula counts, marked as not executed |
| **The trie keeps the first argument's leaf when values tie** | This is a fix found by the trie's unit test. Before it, an equal merge could copy branches. The numbers here are after the fix |
| **I6 has no breadth-first check** | The search check is skipped for I6 in the artifact. `cargo test` checks I6 at 40 documents |
| **The entry scan's reference check, its mutant, and the per-document and per-window numbers** | Added after the first full run, at the advisor's review. The first run's storage numbers are unchanged |
| **The search check samples evenly spaced ops** | So it need not include the anchors, I3's join, or the first ops naming a post-anchor grant. The exhaustive and random checks cover those shapes on small histories |

**By evidence:**

- **Verified:** every number in the tables above, from the artifact.
- **Inferred:** why F fails, and where the chains come from.
- **Not measured:**
  - the stored size in redb;
  - R's query cost;
  - revocation probes with `r > 0`;
  - a tree `Move`'s queries.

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
- **Large inputs:** for 300 sampled ops per input, a walk with a stack computes the true past, and every chain's lookup in S is checked against it, in both indexes, L and R. Sampled membership queries, positive and negative, are checked the same way. F's lookups are not checked on large inputs (corrected 2026-12-03, joint review C28: this said "in both representations", and "breadth-first").
- **Where it runs:**
  - the heavy enumeration runs in the `p1` subcommand, and its output goes in the artifact;
  - `cargo test` runs four vertices exhaustively, the random histories and the mutants, with fixed seeds.

### If the criterion fails

The numbers go to the owner with S1's alternatives:

- a representation that costs more disk;
- a walk bounded per query, with an owner-accepted limit on A3;
- another design.

The metric is not changed after the numbers are seen.
