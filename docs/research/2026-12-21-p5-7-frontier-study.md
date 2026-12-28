# P5-7: the frontier map, a study (Codex, 2026-12-21)

> Historical record. For current scope and status see [work/2-p5.md](../work/2-p5.md).

Codex (`gpt-6.3-astra`, max, read-only) at the coordinating session's request, before D78. Its findings are the evidence for D78; its read counts are derived, not measured.

## 1. Immutability of persisted trie nodes

**Status — verified in code. Deduplication by node ID is sound within one index, on one consistent snapshot of a valid store.**

The study is pinned to `d7776ba59`, based on `f3ca70a13`. The branch advanced to `63e3f4f87` during the study. I checked the intervening diff. It changes only a field-gate test and the acceptance matrix. I changed no files, made no commits, and ran no builds, tests or benchmarks.

File references below abbreviate `crates/deve-ledger/src/store/` as `store/`, its `reach/` subdirectory as `reach/`, and `crates/deve-core/src/` as `core/`.

### Why the IDs are stable

- `Merge::persist` returns an existing `Stored(id)` unchanged. For a draft, it persists the children first, allocates a new node, and remembers the allocated ID in the draft. A second visit to that draft returns the remembered ID. `reach/trie.rs:365–400`.
- `Writer::allocate` obtains the next node ID from the index's counter, advances it with overflow checking, and writes the node under that ID. The writer flushes the counter once per admission that allocates nodes. `reach/disk.rs:146–197,252–271`, `reach/mod.rs:137–139`.
- `remember_leaf` can rewrite a **reach op row** belonging to an earlier operation. It fills the optional `leaf` field. It leaves the chain, position and root unchanged. Chain lengths are also mutable. Neither operation rewrites an existing trie node. `reach/disk.rs:199–204,226–237`, `docs/work/2-s1.md:692`.
- The decoder requires both child IDs to be smaller than the branch's ID, and the children to be distinct. This establishes acyclicity. The traversal also checks decreasing branch bits. `reach/disk.rs:109–144`, `reach/trie.rs:46–96`.

The write algorithm establishes immutability. The decoder's age check alone cannot establish it. The underlying `put` is an upsert, so a corrupt or incorrectly reset allocation counter could overwrite an existing ID. `store/disk.rs:116–123`.

### Where an ID ceases to identify the same subtree

| Event | Safe to reuse a previously observed ID? |
|---|---|
| Another successful append in the same store lineage and index | Yes, for already committed nodes |
| Another root in the same read or command cut | Yes |
| Switching between L and R | No. Separate tables and allocation counters |
| `rebuild_derived` or `recover_derived` | No. The derived tables are recreated |
| Aborting a transaction or restoring a trial savepoint | No, for IDs allocated by that trial |
| Restoring a backup, opening another copy, or using another database | No general guarantee |
| A staged `Draft` link | No. Its identity belongs to one merge |

`reset` zeroes the node and chain counters. At initialization the tables are new. During rebuild, the derived tables are deleted before the reset, and admissions are projected again in causal order. Even a different valid ready order can produce different chain assignments and node IDs.

Evidence: `reach/disk.rs:53–94`, `store/lifecycle.rs:268–293,372–385`, `store/rebuild.rs:22–55,73–122,226–269`, `store/mod.rs:401–406`.

Rebuild also changes the delivery generation, but generation alone is insufficient as a cache identity. A failed trial can return allocation counters to their previous values without changing that generation. See `store/command.rs:147–148,184–219` and `store/commits.rs:519–540`.

**Recommendation.** Bind the traversal and its visited set to a borrowed cut and one `Index`. Do not persist the map or cache it across transactions.

There is one corruption-handling detail for the implementation. If a shared node is reached through a second edge with a tighter incoming bit bound, a bare visited-ID check could skip a bit-order violation. Retain enough information to validate every incoming edge, or use a traversal that checks the structural constraints when combining incoming references. Preserve storage errors and missing-row errors.

## 2. The bound on distinct node reads

**Status — the general bound is proved. The fixture-specific bounds are derived from the construction and code, without execution. The proposal's general claim for shared ancestry is false.**

### Counting convention

I use \((O,T)\) for the number of reach op rows and trie node rows fetched. The total index reads in the question are \(O+T\).

Primary op records, heights, history keys, log frames, chain-length rows, revocation rows and physical redb page reads should be reported separately.

This agrees with `QueryWork` in `store/mod.rs:82–103` and the fetch sites in `reach/disk.rs:344–397`.

Today's `head_covers(h,x)` costs

\[
(2,d(h,x)),
\]

where \(d\) is the number of nodes actually fetched by `trie::get`. It is zero for a same-chain lookup or an empty root. A miss can stop at the first incompatible prefix.

For a valid trie with \(t\) leaves, and \(K\) allocated chains in that index,

\[
d\leq\min\{t,\ 1+\lceil\log_2 K\rceil,\ 65\}.
\]

The logarithmic bound uses the contiguous allocation of chain IDs starting at zero. The bound in the number of leaves follows from the fact that every branch on a search path has a nonempty sibling.

The design note's limit of 64 nodes is off by one. There are up to 64 branch bits **plus a leaf**. For example, a synthetic trie containing keys \(0,1,2,4,\ldots,2^{63}\) visits 65 nodes when looking up zero. This is a structural example, far beyond any practical store size.

Evidence: `reach/mod.rs:141–151`, `reach/disk.rs:219–224,509–513`, `reach/trie.rs:34–69`, `docs/work/2-s1.md:401–403`.

### General bound

Let \(F=\{f_1,\ldots,f_n\}\). Let \(S_i\) be the set of stored node IDs reachable from the root of \(f_i\), excluding its optional own-leaf memo. Let \(t_i\) be its number of stored trie entries.

A nonempty valid binary PATRICIA trie with \(t\) leaves has \(t-1\) branches. Define

\[
B(t)=
\begin{cases}
0 & t=0,\\
2t-1 & t>0.
\end{cases}
\]

Then \(|S_i|=B(t_i)\), and exactly

\[
N(F)=\left|\bigcup_i S_i\right|
    =\sum_i B(t_i)-\sum_{u\in\cup S_i}(\operatorname{mult}(u)-1),
\]

where \(\operatorname{mult}(u)\) counts the roots that reach node \(u\).

Consequently,

\[
\max_i B(t_i)\leq N(F)
\leq\min\left\{\text{stored nodes in this index},\ \sum_i B(t_i)\right\}.
\]

Both extremes are attainable. Identical roots attain the lower bound. Disjoint tries attain the sum.

A useful partial-sharing bound is obtained by identifying a common **physical** set of nodes \(S\). If root \(i\) reaches at most \(b_i\) nodes outside \(S\), then

\[
N(F)\leq |S|+\sum_i b_i.
\]

The missing step in the design note is a proof that the proposed workload gives small \(b_i\).

Evidence: `reach/trie.rs:6–26,168–229,238–300,303–362`, `reach/tests.rs:146–192`.

### Ordinary anchor with a linear tree and common grant

Consider the construction in `reach/scale.rs:208–236` and the repository-wide fixture in `crates/deve-ledger/tests/p2d_fixture/group_f.rs:118–166`.

There is a common grant \(g\), a linear chain of tree creations \(d_i\), and one independently extended text chain per document.

Each final text head's L trie contains two entries.

- The common grant's position.
- Its own document's creating move on the tree chain.

There is one memoized grant leaf shared by all roots, one distinct creation leaf per document, and one distinct branch per document. Plain text extensions preserve the root. Repeating the same grant dependency does not change the result of the merge.

For \(n\) such heads,

\[
\boxed{N_L(F)=2n+1,\qquad (O,T)=(n,2n+1).}
\]

The complete build takes **\(3n+1\) index reads**.

At 2,000 heads this is 6,001 reads. At 16,380 heads it is 49,141 reads. Including a grant as a separate member of the witness-maxima input adds its own row and any previously unseen grant-root nodes.

More generally, if every head has at most \(c\) stored entries, the build costs at most \(2cn\) reads, without needing a sharing argument.

These are bounds for the specified shapes. The 1.38-second review run reported 2,001,000 probes at 2,000 documents. It did not publish the index-row counts needed to reconstruct its exact read cost. See `docs/research/2026-12-20-p5-6d-opus-review.md:15–24`.

### Wide join with descendants at two heights

Consider the withdrawn `Made::Joined` fixture, with one tree join \(J\) over the creations. Each first text op has no parents and names \(J\) as its sole `auth_dep`. Half the text chains then acquire an ordinary extension.

The text roots all represent `full(J)`. Write \(m\) for the number of entries in `full(J)` and \(b\) for the number of branches on the resulting path to \(J\)'s chain.

`push` takes the stored root of \(J\), then incorporates \(J\)'s own leaf. That leaf is memoized. Each text admission independently creates the changed branches on its path. All off-path subtrees are shared. The ordinary text extensions do not change these roots.

For this construction,

\[
\boxed{N_L(F)=2m-1+(n-1)b}
\]

with

\[
b\leq\min\{m-1,\lceil\log_2 K\rceil,64\}.
\]

The construction has \(m=n+1\). Thus the traversal costs at most

\[
n+2n+1+(n-1)\min\{n,\lceil\log_2 K\rceil,64\}.
\]

This is \(O(n\log K)\) with growing key width and linear with a fixed 64-bit key width. The two heights do not affect the sharing.

**For the recorded 60-document counterexample**, my reconstruction of the fixture gives the following counts.

- The original store gives `g1`, `gH` chain 0, `c0`, `m1` chain 1, and `t0` chain 2.
- The first new creation extends chain 1. The other 59 creations acquire chains 3 through 61.
- \(J\) extends chain 3 by the largest-root and earliest-sequence policy.
- `full(J)` has keys \(0,1,3,\ldots,61\). The path to key 3 has five branches, at bits 5 through 1.
- The 60 roots therefore reach \(121+59\times5=416\) distinct nodes. The original `t0` adds two nodes, sharing the grant leaf.

The 61-member base should cost **\((61,418)\), or 479 index reads**. Adding `gH` for witness maxima should cost one further row.

Today's height algorithm performs 960 comparisons on the 61-member base. Each comparison here reads two reach rows and at least one trie node, so it costs at least 2,880 index reads.

The counts of 418 and 479 are predictions to assert in a counting test. I did not execute the fixture.

Evidence: `git show b7be4b070^:crates/deve-core/tests/commands/wide.rs`, lines 26–99, `docs/research/2026-12-20-p5-6d-codex-rereview-2.md:76–99`, `docs/research/2026-12-15-p5-vectors/gen_vectors.py:639–656`, `crates/deve-core/tests/commands/main.rs:141–175`, `reach/mod.rs:56–68,101–134`.

### Counterexample to a general shared-ancestry bound

A common set of ancestors does not imply a common set of stored branches.

Take one grant \(g\) and \(n\) concurrent document creations \(d_1,\ldots,d_n\), each with empty parents and `auth_deps={g}`. For each document admit one first text op whose `auth_deps` contains **all** \(n\) creations.

Each text op has the same tree and grant ancestry. Each root contains \(n+1\) leaves. The leaves are memoized and shared. The inputs to each text merge contain only the grant leaf and the creation leaves. No input supplies any of the required branches.

Every text admission therefore persists \(n\) new branches.

\[
\boxed{N_L(F)=n^2+n+1.}
\]

The history contains only \(2n+1\) ops, although it names \(\Theta(n^2)\) dependencies. The heads are all at the same height, so today's maxima algorithm needs zero reach reads on those heads alone.

There is a stronger variant with only \(O(n)\) named dependencies. First make two tree joins over the even and odd creation chains respectively. Give every first text op those same two joins as its witnesses. For sequentially allocated creation-chain keys \(1,\ldots,n\), the two input tries interleave throughout the key space. Except possibly for the branch over keys 0 and 1, every branch of their combined trie contains keys from both joins. Those branches must be created anew for every text admission. The resulting \(N_L(F)\) is still \(\Theta(n^2)\).

These constructions satisfy the relevant structure and authorization conditions with appropriate valid operations, distinct intents and a suitable grant. The extra witnesses are permitted for admitted ledger operations. A product command builder need not generate them itself.

Evidence: `crates/deve-ledger/src/check.rs:28–33`, `views.rs:45–74`, `authz.rs:88–140`, `reach/mod.rs:110–131`, `reach/trie.rs:238–300,365–400`.

### When the build cost is exactly \(n+N(F)\)

It is exact for a complete successful traversal with the following implementation.

1. Fetch each distinct member's reach row once.
2. Record its own chain and position.
3. Traverse every nonempty root, checking the visited set **before** fetching a node, including the root.
4. Fetch each newly encountered node once.
5. Do not separately fetch `size`, the own-leaf memo, or the same member row for maxima.

A subsequent admitted-ID membership query costs \((1,0)\), or zero with an already available reach row.

Primary admission checks remain separate. A preliminary `size` pass adds one node fetch per nonempty root unless the fetched root is retained. Calling today's `any_entry` independently per root costs \(\sum B(t_i)\).

The note is right to avoid a `Merge::union` fold for this guarantee. Its explanation is slightly too strong. `Draft` and `Stored` never compare equal, but stored children under a draft can still compare equal, and a union may return an original link. There is no general once-per-distinct-node guarantee for the fold. `reach/trie.rs:99–103,224–245,282–299`.

## 3. Descending `replay_heads`

**Status — correctness proved for admitted histories. Reverse iteration is supported by the underlying store. The current public cut API would need an extension.**

Let

\[
V=\{x\mid x.target=t,\ x\text{ visible on }b,\ x\in\operatorname{closure}_L(F)\}.
\]

The desired result is \(\max_R(V)\).

Two properties establish the algorithm.

- Every R parent of an element of \(V\) is in \(V\). Stage 9 preserves the target and branch visibility along parents, and every R edge is an L edge.
- Every strict R ancestor has smaller height. Admission computes height using both dependency sets.

Evidence: `crates/deve-ledger/src/views.rs:18–74`, `store/engine.rs:549–573`, `core/version.rs:133–172`.

### Algorithm

Build \(M_L(F)\) once. Traverse the target's history in descending `(height, OpId)` order. Maintain an initially empty set of winners \(H\) and an initially empty running R map.

For each history ID:

1. Read its header and discard invisible operations.
2. Test membership in \(M_L(F)\).
3. For a member, fetch its R row.
4. If the running R map covers that row, discard it.
5. Otherwise add its ID to \(H\) and incorporate its own R position and its R root into the running map.

Keep one R visited set across all winner additions.

**Proof.** After every step, every processed member is covered by a winner. An uncovered member cannot be dominated by a previously processed member, because that member itself is covered by a winner. A later member cannot dominate it because later members have smaller or equal height. Equal-height distinct operations are incomparable. Adding only winners therefore preserves the invariant and returns exactly the R maxima.

Skipping a covered member's root is safe by transitivity.

### Descending access and cost

`ReadCut::visit_history` currently exposes the ascending range only. `HistoryOrder` has a 73-byte key containing the DAG, big-endian height and raw ID. The underlying redb range implements `DoubleEndedIterator`. The store already uses `next_back()` on another ordered range.

Evidence: `store/reader.rs:276–309`, `store/disk.rs:254–260`, `store/engine.rs:393–398`, `Cargo.lock:1405–1406`, cached `redb-5.0.0/src/table.rs:973–979`.

Add an internal descending visitor over the existing range. Preserve its empty-value check and key decoder. No additional persistent index is needed.

Let \(r\) be the history rows visited, \(v\) the visible rows, \(m=|V|\), and \(H=\max_R(V)\).

| Method | Reach index reads | Additional history-ID storage |
|---|---:|---:|
| Descending visitor | \((n+v+m,\ N_L(F)+N_R(H))\) | Output winners only |
| Existing ascending visitor, filter then reverse | Same | \(32m\) bytes of raw IDs |
| Buffer the whole history before filtering | Same | \(32r\) bytes of raw IDs |

These counts assume one L row per visible operation and one R row per selected operation, reusing that R row when adding a winner. Explicit-member shortcuts can reduce them. Add \(r\) history keys and \(r\) primary header reads separately.

The running R map can itself be large. A descending visitor removes the history-ID buffer, while leaving the map's memory problem to be solved.

There is also an exact alternative worth measuring. Visit in ascending order, decode each selected operation, remove its direct parents from a running head set, then add the operation. R-downward closure proves this correct. It needs no R trie reads and costs \(m\) additional body loads and decodes, plus processing the parent edges. The differential oracle in `crates/deve-core/tests/views/replay.rs:7–31` already uses the underlying direct-parent identity.

For a multi-document scope, reuse \(M_L(F)\) across targets. `scope_heads` must still perform its final L reduction. `project_base` returns both the R parents and their L maxima. These are distinct results. See `core/version.rs:183–217` and `core/read.rs:850–862`.

## 4. Strict coverage and stale own-chain entries

**Status — proved. Two own positions suffice, but the second-highest position is unnecessary for computing maxima.**

For an index \(I\), let \(T_f(c)\) be the literal position stored at chain \(c\) in member \(f\)'s trie, with an absent entry denoted by \(\bot\), smaller than position zero.

Write \(c_f,p_f\) for the member's own chain and position. The effective map of one member is

\[
E_f(c)=
\begin{cases}
p_f & c=c_f,\\
T_f(c) & c\ne c_f.
\end{cases}
\]

The chain policy ensures that each chain is an ancestor-ordered sequence. Every extension uses an admitted own-DAG parent that is still the chain's tail. `push` inherits that parent's root and merges the complete maps of the other dependencies. A fresh chain starts at position zero.

It follows by induction that:

1. \(E_f(c)\) is the highest position on chain \(c\) in the inclusive closure of \(f\).
2. Any literal entry for \(f\)'s own chain satisfies \(T_f(c_f)<p_f\). Such an entry could only have come from an earlier dependency.
3. For every chain, all positions at or below the highest reached position are in the closure.

Evidence: `reach/mod.rs:1–2,56–68,101–151`, `reach/disk.rs:240–268`, `reach/trie.rs:314–319`, `docs/work/2-s1.md:386–400`.

Define two aggregates

\[
A(c)=\max_{f:c_f=c}p_f,\qquad
T(c)=\max_{f\in F}T_f(c).
\]

Then

\[
M(F)(c)=\max\{A(c),T(c)\}.
\]

For a member \(f\), the exact strict-coverage predicate is

\[
\boxed{f\text{ is non-maximal}\iff
 A(c_f)>p_f\quad\lor\quad T(c_f)\geq p_f.}
\]

The first disjunct detects a higher member of the same chain. The second detects a qualifying trie entry. Member \(f\) cannot supply that entry itself, since its own literal entry is strictly smaller than its position. A stale entry supplied by another member of the same chain is harmless because its effective own position is even higher.

This proof also permits deduplicating a shared subtree without recording which member supplied each entry.

### Implementation consequence

For maxima alone:

1. Keep only the highest own member per chain. Every other member on that chain is already non-maximal.
2. Scan the roots. Whenever a leaf's position reaches the highest own member of its chain, mark that member non-maximal.
3. Return the unmarked members.

This needs only the candidate chains in the aggregate table. No second-highest own position is required.

If the API explicitly needs the maximum own position **excluding a given member**, two highest distinct positions suffice. Use the second when excluding the highest, and the highest otherwise.

A single inclusive map without the distinction between own positions and literal entries is insufficient for strict coverage. For example, let \(x\) be at position \(p\) and let a different-chain member \(y\) cover \(x\) exactly through a leaf at \(p\). Both \(\{x\}\) and \(\{x,y\}\) give \(M[c_x]=p\). Only the second makes \(x\) non-maximal.

`Frontier` is a set, so duplicate IDs are eliminated. Its members need not be an antichain. `crates/deve-model/src/frontier.rs:6–25,52–61`.

The complete maxima scan still costs \((n,N(F))\), with no second reach-row pass if the candidate rows are retained.

## 5. Where the approximately 94 µs per operation goes

**Status — the operation counts below are derived from code. The elapsed-time shares are unverified.**

The review actually documents more of the environment than the design note. It reports single release runs on a Mac, with `testkit` enabled and the shadow oracle disabled. It studied the earlier builder at `eff5a7862`, read at `42510fc2a`. The scratch benchmark's signer, exact input layout, cache state, subscriptions and timing boundaries remain unknown.

Source: `docs/research/2026-12-19-p5-6c-opus-review.md:1–7,71–73,105–113`.

| Inserts | Reported elapsed | Amortized time |
|---:|---:|---:|
| 10,000 | 0.8 s | 80 µs |
| 100,000 | 8.8 s | 88 µs |
| 400,000 | 37.6 s | 94 µs |

These observations are consistent with roughly linear growth over the measured range. They do not establish a linear worst-case bound or a phase breakdown.

### Per-operation accounting

Assume a successful command producing \(q\) distinct one-character inserts on one document, one op per splice, with no duplicate deliveries, wakes, holds, rejection, concurrent intervening admission or relevant revocation. The steady-state count below applies after the first insert, with one parent and empty `auth_deps`.

Let \(v\) be the number of matching text views that actually receive an incremental update after commit.

| Work | Count per steady-state insert |
|---|---:|
| Construct an owned edit `Op` from the cursor | 3 |
| Canonical new-op body encodings | 5 |
| SHA-256 `OpId` computations on the new body through incoming delivery | 6 |
| Additional SHA-256 `OpId` computation on the stored authorization grant | 1 |
| Additional new-op ID computations during incremental view updates | \(v\) |
| Device signature | 1 |
| Strict incoming signature verification | 1 |
| Wire frame encoding | 1 |
| Checked incoming body decode | 1 |
| Checked stored grant decode | 1 |
| Checked text-kernel application | 1 |
| Trusted reporting text-kernel applications | \(v\) |
| L and R reach op rows written | 2 |
| L and R chain lengths updated | 2 |
| Fresh trie nodes for a plain tail extension | 0 |
| Other ordinary table puts | 7 |
| Ordinary parent-head removal | 1 |

The important finding is that **the steady-state path does substantial repeated work even with zero trie-node allocation**.

### Body construction, hashing and signing

The five encodings come from three passes.

| Pass | Encodings | New-body ID hashes |
|---|---:|---:|
| `Build::prepare` through `Graph::build_bounded` | 1 | 1 |
| Writer preflight, including cursor advancement | 2 | 2 |
| Writer execution, including cursor advancement | 2 | 2 |
| Incoming decoding | 0 | 1 |

`Build::body` computes the next parent ID using `op_id(&encode(&op))`. Both writer passes independently encode and hash the returned op again. Preflight checks dependency availability and body size. Execution checks agreement with the planned ID before signing.

Evidence: `core/command/edit/build.rs:42–110,122–182`, `core/command/graph.rs:60–103`, `store/command.rs:429–435,462–509`.

The incoming path decodes, checks static predicates and binding, looks for a duplicate, and verifies the signature of a new op. Stage 10 then retrieves the stored grant through `Context::grant` and `admitted`, parses its frame, performs a checked body decode and recomputes its ID. The stored grant's signature is not verified again.

Evidence: `store/engine.rs:143–217`, `store/probes.rs:24–31,159–170,225–255`, `store/lifecycle.rs:478–490,517–541`, `crates/deve-ledger/src/decode.rs:97–114,125–139,254–267`, `hash.rs:30–44`.

Thus the ordinary path has **seven SHA-256 operation-ID hashes per insert before view updates**, including the grant hash. This excludes hashes internal to signatures and the command-wide hashes.

The straightforward key-validation count is four before view updates. The incoming decoder validates the signer, signature verification constructs and validates it again, and the stored grant decoder validates both its signer and grantee. Each trusted view decode adds another signer-key check.

The product device holds a signing key. The test helper builds one from a seed for each call. With the pinned dalek implementation, signing with the resident key includes three SHA-512 computations, and strict verification includes one. Constructing a signing key from a seed adds another expansion and public-key derivation. The scratch benchmark's actual signer must be established before assigning these costs to its timing.

Evidence: `apps/deve/src/device.rs:143–167`, `crates/deve-ledger/src/crypto.rs:39–47,60–93,117–130`, `crates/deve-core/tests/commands/main.rs:42–50`, cached `ed25519-dalek-2.2.0/src/signing.rs:104–105,566–568,811–814,865–878` and `verifying.rs:357–374`.

### Judgment and reach reads

For each later insert the immediately preceding insert carries both the document creation and the grant in its L past.

The judge checks dependency state, dependency rules version, parent target and branch, document creation, grant presence and authorization, revocation, and the text-kernel result. The document creation and grant require two separate L membership queries.

For each indirect membership query with one parent, `membership` reads the target's primary state, its reach row, the parent's reach row, and one path in the parent's trie.

The two queries therefore cost

\[
(4,d_{\rm create}+d_{\rm grant}).
\]

Index admission then reads the parent reach row once per index, checks each chain length, and reads the root for its size when that root exists.

Writing \(\delta_I=1\) for a nonempty parent root in index \(I\), the steady-state reach reads for judgment plus admission are

\[
\boxed{(6,\ d_{\rm create}+d_{\rm grant}+\delta_L+\delta_R).}
\]

For the simple two-leaf L trie and empty R trie, both successful searches read a branch and a leaf. This gives **\((6,5)\), or 11 reach op/node reads**, plus two chain-length reads and the separate primary and height reads.

The plain insert does not need an `IndexedReplayPast::contains` call on the ordinary whole-version fast path. The kernel resolves its parent, checks duplication, range and capacity, inserts the character, and updates the event store, frontier, effect counts and critical prefixes. Concurrent histories may require the walker and more work.

Evidence: `crates/deve-ledger/src/rules.rs:78–144`, `views.rs:45–74`, `authz.rs:88–140`, `reach/disk.rs:424–475`, `store/engine.rs:272–322,657–716`, `crates/deve-crdt/src/text/egwalker.rs:1128–1201,1211–1225,1394–1469,1540–1562`.

A relevant revocation adds a range result and potentially another traversal of the dependencies. An initial cold document load adds a separate replay. Neither belongs in the simple steady-state count.

### Writes and allocations

Each successful steady-state extension writes its two reach op rows and two chain lengths. The other seven puts are `Docs`, `DagLog`, `Ops`, `Heights`, `HistoryOrder`, `Intents` and `Heads`. It removes its parent from the branch-head table. This gives **11 logical puts and one removal** before command-wide receipt and delivery bookkeeping.

A first op or a fork can start new chains. A merge writes the surviving draft nodes, updates the allocation counters, and can rewrite earlier op rows to memoize their own leaves. Its cost depends on the actual input roots.

Evidence: `store/engine.rs:202–216,375–413,549–597`, `reach/disk.rs:162–204,219–273`.

For a one-byte ASCII insert with a single parent and no authorization dependencies:

- The canonical body has \(213+32+1=246\) bytes.
- Its wire frame has 314 bytes. The stored versioned value has 315 bytes.
- The encoder's initial capacity is \(141+32+64=237\) bytes. It is nine bytes short on this common shape, so the buffer must grow.

Each cursor construction owns the text and clones frontiers. The graph keeps a bounded set of dependency edges for the edit chain. Delivery, key tagging, grant decoding, conversion to a text event, and kernel preparation introduce further temporary buffers and copies. The replica's charging formula increases by 153 bytes for one event, one character and one parent link. That is a cache-accounting quantity, not measured resident memory.

Evidence: `crates/deve-ledger/src/encode.rs:10–50,62–68`, `wire.rs:14–17,40–64`, `store/engine.rs:605–629,894–917`, `core/command/edit/build.rs:75–108`, `core/command/graph.rs:89–103`.

There is also \(O(q)\) transient state:

- Normalized edits, the edit plan and gap flags. `testkit` additionally collects normalized edits and owned text.
- The preflight `HashSet<OpId>` of earlier operations, released before execution.
- The occurrence vector containing IDs and result tags.
- The complete admissions vector and the event's clone of that vector.

The streamed receipt writes 33 bytes per occurrence, in pages of 1,024 operations. At 400,000 inserts that is 13.2 MB of occurrence payload across 391 pages. The detail emitter is visited twice. The command computes a receipt fingerprint, and the delivery commit computes another fingerprint incorporating 32 bytes per admitted ID.

The default 1 MiB delivery-row budget abbreviates a sufficiently large commit. The full admissions vector is still retained for `CommitInfo`.

Evidence: `core/command/edit/mod.rs:131–233`, `store/command.rs:462–487,540–605`, `store/requests.rs:389–443`, `store/commits.rs:316–355,385–418,449–457`, `store/mod.rs:292–297`.

### View and event work

After durability, `Engine::finish_command` invokes the cache update and publishes an event.

For every matching incrementally updated text view, the store reads the record and frame again, parses the admitted body, recomputes its ID, and applies the trusted reporting entry. The reporting sink collects runs and constructs strings for inserted text. A watched view also updates its rope.

`CommitEvent::from_commit` clones the complete admissions vector. Publishing shares the event through an `Arc`.

Evidence: `core/engine.rs:71–89,213–219`, `core/cache.rs:349–384,435–494`, `store/view_replica.rs:171–195,216–252`, `core/events.rs:89–95,162–166,185–229`.

The watched rope has a genuine algorithmic risk. Its run list is a `Vec`. Splitting can scan it, and insertion can shift the remaining runs. Repeated prepends of distinct operation IDs can take quadratic movement in the number of runs. This does not establish that the review benchmark exercised that path. `core/rope.rs:54–121`, `docs/work/2-p5.md:589–593`.

### Inherent and changeable work

| Required by the present contract | Candidates for optimization |
|---|---|
| A canonical identity and valid signature for each distinct emitted op | Repeated encoding and hashing across cursor and writer passes |
| Correct admission, dependency, authorization and kernel checks | Repeated checked decoding of an unchanged grant, subject to preserving all validation and revocation semantics |
| Durable storage of every admitted op and its required projections | Buffer sizing, temporary copies, repeated row lookups and allocation reuse |
| Pre-sign dependency checks and agreement between planned and signed operations | Sharing the canonical bytes and ID within a pass while retaining independent plan checks |
| Atomic command settlement and durable receipt | Admission-vector duplication and unnecessary post-commit work |
| Correct view updates for interested consumers | Run-list representation and cache-update strategy |

There is one `Durability::Immediate` write transaction and one durable commit boundary on the successful command path. A measurement should expect the normal durable flush at command granularity. The code does not promise exactly one particular operating-system `fsync` syscall. See `store/command.rs:147–148,184–209,238–254`, `store/mod.rs:673–689`, `docs/work/2-s1.md:470–472`.

I would not assign percentages of the 94 µs from these counts. Signing, strict verification, repeated public-key decoding, redb operations and kernel work have very different unit costs.

### What the counting run should establish

Measure the same sizes with the product signer and the review signer separately. Record warm and cold replicas, no matching view, a resident view, and a watched view. Keep shadow walks disabled and record the feature set.

Count and time preparation, preflight, signing, verification, grant decoding, judgment, reach admission, kernel application, receipt writing, commit, cache updates and publication independently. Record peak memory, allocations, logical row operations, page writes, actual flushes, and the time interval for which the writer is held.

Assert the five encodings, six new-body ID hashes, one grant ID hash, one signature, one verification and zero steady-state new trie nodes. Count departures from the simple-chain assumptions separately.

One further correction to the design note is the request-size estimate. A one-byte ASCII splice uses 13 bytes, including its position, deletion length and string length. With a one-head base, the canonical request uses \(187+13q\) bytes. The 16 MiB byte ceiling therefore permits at most **1,290,540** such splices by this calculation. Other field or semantic limits may reduce the usable number. The note's 1.6 million estimate is too high.

Evidence: `crates/deve-model/src/request.rs:106–123`, `request/command.rs:184–189,329–347,481–502`.

## 6. Dense ancestry

**Status — the size calculations and read bounds are proved. Acceptable latency is unverified. A separate memory and work-selection rule is necessary.**

### What the specifications actually bound

The current contract supplies several different limits.

| Limit | Consequence |
|---|---|
| G9, 1 MiB signed op body | Limits the actual operation, including its exact dependencies and payload |
| 16 MiB canonical write request | Limits the bytes supplied by the client, including explicit base IDs |
| `u32 count` followed by 32-byte IDs for frontier registration | At most 524,287 client-registered heads under the multipart limit |
| Host-issued frontier reference | May represent a wider version while retained |
| Size of the transitive ancestry of one head | No corresponding bound in terms of the request's head count |

Sources: `docs/work/2-s2.md:608–622,972–988,1110–1127,1490–1491,1515`, `crates/deve-model/src/frontier.rs:6–25`.

For an anchor with \(n\) payload heads and \(a=|\max_L(B\cup\{g\})|\) authorization dependencies, the encoded body is

\[
185+|\text{name}|+|\text{message}|+32(n+a)
\]

bytes, with string lengths in bytes.

For a one-byte name and an empty message:

| Witness shape | Largest \(n\) under G9 |
|---|---:|
| \(a=n+1\) | 16,380 |
| \(a=n\) | 16,381 |
| \(a=1\) | 32,761 |

This follows directly from `crates/deve-ledger/src/encode.rs:10–56,87–89,120–124` and `core/command/anchor.rs:18–32`.

The explicit anchor command request itself can fit 524,283 IDs with the same minimal strings. The builder computes witness maxima before it can check G9 on the resulting body.

Thus a base much wider than 16,380 can already incur expensive work before refusal. Other callers can also encounter large frontiers independently of anchor construction.

### Cost of a dense map

Suppose \(n\) heads have disjoint stored tries with \(n\) leaves apiece.

\[
N=n(2n-1),\qquad O+T=2n^2.
\]

For \(n=16,380\):

| Quantity | Count |
|---|---:|
| Reach op rows | 16,380 |
| Trie nodes | 536,592,420 |
| Total reach reads | **536,608,800** |
| Raw visited IDs at eight bytes each | 4,292,739,360 bytes |
| Raw map entries for \(n^2\) distinct ancestor chains at 16 bytes each | 4,292,870,400 bytes |

The last two rows are each about 4 GiB, before hash-table overhead and the member data. The full map plus the visited set is incompatible with the 768 MB server target.

Even the maxima-only variant that stores information for just the candidate chains still has the visited-set problem.

### Comparison with today's maxima algorithm

Let \(n_h\) be the number of members at height \(h\). For an antichain, today's algorithm performs exactly

\[
P=\frac{n^2-\sum_h n_h^2}{2}
\]

comparisons. For a general set this is an upper bound because covered candidates are discarded and searches stop at a hit.

Its reach cost is

\[
\boxed{(2P,\ \sum_{j=1}^{P} d_j).}
\]

This derives from `store/command_cut.rs:426–453` and `reach/disk.rs:509–513`.

For the same dense \(n=16,380\) heads, excluding the separate grant:

| Heights | Comparisons | Reach op rows | Total if each path costs one node |
|---|---:|---:|---:|
| All equal | 0 | 0 | 0 |
| Two equal-sized levels | 67,076,100 | 134,152,200 | 201,228,300 |
| All distinct | 134,144,010 | 268,288,020 | 402,432,030 |

The last column is conditional on path lengths. It illustrates why the relative cost cannot be inferred from the number of comparisons alone.

For distinct heights, the dense traversal starts beating the old rule when the average path costs slightly more than two nodes. For two balanced levels, it requires slightly more than six. For equal heights, there is no possible reach-read saving from building the full map for maxima.

The average path depends on trie topology and the queried chain keys. Dense tries can reject unrelated keys at the root.

The two withdrawn rules are relevant precisely here. I inspected the four named commits. `b46141181` moved the antichain check ahead of the height comparison, losing the equal-height shortcut. `d5305b61a` budgeted comparisons against repeated entry counts and could retain the quadratic two-height behavior. The reversions and their reasons agree with `docs/work/2-p5.md:905–914`.

### B5 is a separate cost

The existing `antichain_choice` first fetches member rows and the sizes of nonempty roots. Let \(z\) be the number of nonempty roots.

For an antichain that completes the check, its cost is

\[
\begin{array}{ll}
\text{literal}&(n,\ z+\sum_{i\ne j}d_{ij}),\\
\text{scan}&(n,\ z+\sum_i B(t_i)).
\end{array}
\]

The literal check uses already fetched member rows. Charging two more op rows per pair would overcount it.

For the dense case, \(\sum t_i=n^2\), so today's choice takes the literal check. Its cost is \(n\) op rows, \(n\) size reads and up to \(n(n-1)\) paths. It too may benefit from deduplication when structure is actually shared.

`NotInPast` is independent. If all payload heads are direct dependencies, each still has its primary state and reach row read, but needs no dependency traversal. Admission of the new anchor's own reach roots is another separate cost.

Evidence: `reach/mod.rs:159–216`, `reach/disk.rs:424–456,477–507`, `crates/deve-ledger/src/views.rs:125–151`, `docs/work/2-s1.md:404–410,456–465`.

An optimization to command preparation does not remove B5's trial cost.

### History required to construct the dense case

For truly disjoint tries with \(n^2\) distinct leaves, leaf memoization implies at least \(n^2\) distinct contributing operations. The store must already contain the \(N\) stored nodes.

One construction uses \(n\) independent grants, one document creation per grant, \(n-1\) concurrent first text operations per document, and a join of those text operations on each document. The join extends one text chain. Its L trie contains the other \(n-2\) text chains, the creation chain and the grant chain. This gives \(n\) leaves per final head and \(n(n+2)\) operations in total. The grants can be supplied together at bootstrap, subject to the signed-entry constraints.

At this scale, the L node keys and encoded values alone occupy approximately 18.5 GB logically, before redb overhead, primary records or R.

The construction is expensive to create. Every later command can nevertheless ask about the same ancestry again. There is no amortization guarantee across independent requests.

Moreover, the two-interleaved-joins counterexample in §2 produces quadratic stored branches from only linear many operations and dependency references. Counting prior operations alone cannot bound the map's work.

### Recommended rule

**Keep today's exact paths available and make the frontier map a bounded optimization.**

1. Preserve the existing height shortcut. Equal-height maxima should finish without a reach traversal.
2. Preserve cheap direct-ID and small-frontier paths. A singleton pointing into a huge history is an especially important negative control.
3. Set a hard temporary-memory budget for the map, visited set and traversal buffers. Account for allocated capacity, including hash-table overhead.
4. Select between the existing algorithm and the map using actual index-read counts. A sum of trie sizes is a valid upper-bound input, but it cannot predict physical sharing.
5. For expensive maxima searches, consider advancing the old comparison algorithm and the traversal in alternating bounded quanta of reach reads. Stop when either exact computation completes. With equal quanta and no memory abort, the work is bounded by twice the cheaper computation plus one quantum. If the map exhausts its memory budget, discard it and resume the old computation.
6. For membership workloads, make construction lazy and retain an exact fallback when the map budget is exhausted. Do not repeat a partially completed view feed or publish partial results.

The alternating algorithm's bound concerns logical reach reads. Its constant factors and extra state require measurement. An implementation must make a long trie lookup resumable or include its maximum overshoot in the quantum bound.

For maxima, another promising option is a simultaneous traversal by key prefix that retains only candidate-chain information. At a binary prefix, combine references to the same stored node, partition the references by the next bit, and carry a decoded compressed node until its own split bit. References to the same valid subtree converge at its prefix, including references reached through different compressed paths. A depth-first traversal can keep at most \(O(65n)\) outstanding references across the prefix stack. This could avoid retaining every visited ID. It deserves a separate proof and differential test before adoption. It does not remove the full membership map's potentially large output.

A new product cap would require an owner decision. S1 already accepts expensive valid anchor checks in Phase 2 and requires reporting checks over two seconds. It explicitly rules out refusing a valid B5 anchor on this basis. See `docs/work/2-s1.md:490,522–530,537,559`.

## 7. Equivalence at the five call sites

**Status — equivalent on valid admitted inputs under the conditions below. The error and visibility contracts remain the responsibility of the callers.**

Let \(q\) denote the number of admitted non-direct IDs actually tested using an already built map.

| Site | Replacement and reach reads | Conditions for equivalence |
|---|---|---|
| **a. `maximal`** | Strict L coverage, \((n,N_L(F))\) for a complete build | Validate every explicit member first. Continue checking the required heights. Empty input gives an empty frontier. Preserve the height shortcut. |
| **b. `view_replica::load`** | Build \(M_L(F)\) once, then \((n+r,N_L(F))\) for \(r\) scanned log rows | Validate the entire frontier before scanning. Keep the target, visibility check, original log order, replay-error propagation and document sequence check. |
| **c. `version::replay_heads`** | Descending R winners with L membership, \((n+v+m,N_L(F)+N_R(H))\) | Use L for selection and R for maximality. `Repository` and empty input return root immediately. |
| **d. `version::contains`, `base::contains`, `base::covers`** | Reuse one L map, \((n+q,N_L(F))\) | Keep direct-ID shortcuts and the existing treatment of missing IDs. `covers` of an empty head set is true. Validate the base before reducing or projecting it. |
| **f. `base::membership` for undo and redo** | Reuse \(M_L(B)\) across the whole control, \((n+q,N_L(B))\) | Preserve the order of target selection, visibility, control-level checks, refusal and missing-dependency errors. A bounded fallback is still needed. |

The view-load formula excludes the separate R queries made by the replay kernel and the frame reads used to decode the log. The design note's `N(F) + rows` omits the \(n\) frontier-row reads.

Evidence: `store/command_cut.rs:237–276,407–477`, `store/reader.rs:233–255`, `store/view_replica.rs:330–377`, `core/version.rs:49–82,117–217`, `core/command/base.rs:7–169`, `core/command/control.rs:35–75,114–148`.

### Edge cases that must remain explicit

**Empty frontier and root.** A root frontier represents the empty closure. Membership is false for every admitted op. A view load returns an empty view without scanning the log. An empty anchor is permitted. Reserved tree nodes such as `ROOT` and `TRASH` have their own rules and must never be looked up as operation IDs. See `core/command/tree.rs:122–142`.

**Governance and other branches.** An L closure can contain governance operations and invisible operations. Do not filter them out during map construction. A visible op can reach another visible op through an invisible dependency. Apply visibility at the caller's projection boundary.

Explicit branch command bases require admitted, visible non-repository operations. Repository reads have different checks. An anchor payload can contain governance heads. `At::Anchor` must retain its anchor and branch checks. `view.inclusion` must continue returning membership and visibility separately.

Evidence: `core/version.rs:49–114`, `core/read.rs:789–814`, `docs/work/2-s2.md:1497–1499`.

**Non-admitted IDs.** `covers_l` and `covers_r` return `None` when either ID is not admitted. `maximal_l` returns `None` if any input is not admitted. A missing reach row for an admitted ID is a storage error. An empty map lookup cannot distinguish these cases.

The two internal `contains` helpers currently return true immediately for an explicitly present ID and otherwise accept only `Some(true)` from the checked probes. Their callers generally establish admission first. A checked public map constructor should retain the public admission contract. Replacing an unvalidated invocation mechanically would change behavior.

**`branch_heads`.** The extra optimization here uses \(M_R(P)\) for the exact proposal heads \(P\). Keep those heads and add every main head outside their R closure. With \(p\) proposal heads and \(a\) main heads, this costs \((p+a,N_R(P))\), with shortcuts when either side is empty. The `MAIN` path needs no reach reads. Using L would incorrectly remove heads covered only through `auth_deps`.

**`base::parents`.** Keep its descent through the current DAG outside the base. The L map supplies the inclusion predicate. The encountered members then need **R maxima**, for which the strict-coverage algorithm also works. The existing threshold is 64 encountered operations, not 64 comparisons. Above it the current code walks their own-DAG history. Its body-read cost should be compared separately with the R map's reads.

**`IndexedReplayPast::contains`.** This is a related sixth use with a different contract. It asks for membership in the strict parent past of one event, sometimes before that event is admitted. The correct map is \(M_R(\text{event.parents})\). A map including the event itself would be wrong. L would also be wrong.

The current code treats a non-admitted replay candidate as `StoreCorrupt("replay candidate")`. It retains the original index error even when the kernel reports a generic failure. Preserve that behavior. For a single direct parent or few candidates, its current one-target-row shortcut is likely preferable.

Evidence: `store/replay.rs:12–45,48–92`, `reach/disk.rs:420–456`.

**Control flow.** The `PROBES` threshold is 65,536 comparisons. On exhaustion, the existing helper walks the L history downward and keeps seen IDs. Replacing it can eliminate that history walk on favorable shapes. It cannot safely replace the threshold with an unlimited map allocation.

The earlier S2 review identified repeated tree coverage checks. The pinned implementation already caches both the current and stale result through `Before`, although it still checks the supplied base before reduction. See `core/command/tree.rs:221–244` and `docs/work/2-p5.md:904–914`.

## 8. Proposed ownership and API

**Status — design recommendation. No implementation or contract change has been made.**

Keep the representation, traversal, strict-coverage predicate and read accounting inside `deve-ledger::store::reach`. This module already owns the chain representation, the distinction between L and R, node decoding, and the index fetch counters.

The core layer should decide which frontier defines the requested version, visibility, and the order of command checks.

A possible API shape is:

```rust
// Public cut-level interface, schematic.
impl CommandCut<'_> {
    fn frontier_l(
        &self,
        members: &Frontier,
    ) -> Result<Option<FrontierQuery<'_>>>;

    fn maximal_l(
        &self,
        members: &Frontier,
    ) -> Result<Option<Frontier>>;

    fn maximal_r(
        &self,
        members: &Frontier,
    ) -> Result<Option<Frontier>>;
}

impl ReadCut<'_> {
    fn frontier_l(
        &self,
        members: &Frontier,
    ) -> Result<Option<FrontierQuery<'_>>>;

    fn visit_history_desc(
        &self,
        target: Target,
        visit: impl FnMut(u64, OpId) -> Result<bool>,
    ) -> Result<()>;
}

impl FrontierQuery<'_> {
    fn contains(&mut self, id: OpId) -> Result<Option<bool>>;
}
```

The signatures illustrate ownership. The actual lifetime and generic details should follow the existing `Rows<T>` and cut adapters.

Internally I would separate three operations:

- A checked frontier constructor, which establishes admission and binds the index and snapshot.
- An incremental aggregate that accepts an already fetched row, incorporates its own position and visits its root, and can answer membership from an already fetched row.
- A maxima-only visitor that tracks the highest candidate per chain and its covered flag.

The incremental interface is needed for descending replay. It also prevents reading a winning row twice. Keep raw chain IDs, positions and root IDs private to the ledger.

`FrontierQuery` can hold either a completed map or the bounded fallback state. The choice should be invisible to callers. Avoid exposing an incomplete map as a valid negative answer.

For a multi-target read or a control command, hold the query for the duration of the relevant operation at that cut. Rebuilding it inside each call to `contains` would defeat the purpose.

### Memory accounting

| Structure | Raw payload |
|---|---:|
| Inclusive chain-to-position map | 16 bytes per distinct chain |
| Visited node IDs | 8 bytes per distinct node |
| Two positions and a chain, if explicitly retained | 24 bytes per chain |
| Maxima candidate with chain, position and `OpId` | 48 bytes before flags and padding |
| Buffered history IDs | 32 bytes per ID |

These are field sizes. Hash-table bucket capacity, control bytes, load factor, allocator overhead, temporary growth, and structural-validation metadata increase them. A dense map's peak must be measured during construction, since the map and visited set coexist. A completed immutable membership map can discard the visited set. An incrementally growing replay map needs to retain its deduplication state.

No new dependency or persistent table is necessary for the basic approach.

## 9. Property tests, differential tests and read assertions

**Status — proposed acceptance evidence. None of these tests was run in this study.**

Use independent explicit closures as the semantic oracle. Today's probes are a second oracle. Agreement with probes alone would miss a defect shared by both implementations.

Existing starting points are `reach/tests.rs:130–245,272–360,405–432`, `crates/deve-ledger/tests/command/transaction.rs:403–518,1261–1342`, and `crates/deve-core/tests/views/replay.rs:7–82`.

### Properties

Generate small admitted DAGs with arbitrary legal splits between parents and authorization dependencies. Vary admission orders, chain donors where the test adapter permits them, forks, joins, repeated ancestors, visibility, targets and equal heights.

For both indexes and every generated member subset:

- Compare every map lookup against explicit reflexive closure and the disjunction of current `head_covers` answers.
- Compare strict maxima against explicit pairwise distinct-member coverage.
- Check that reducing a set to maxima preserves its closure.
- Check independence of root traversal order.
- Compare incremental addition against building the same union in one pass.
- Independently enumerate root-reachable stored IDs and compare that set with the traversal's fetches.

Include direct negative controls for omitting own positions, treating position zero as absence, using `>` instead of `>=` for literal entries, ignoring higher same-chain members, comparing only the inclusive map, using L for R maxima, and deduplicating with a visited set shared between indexes.

Construct a stale own-chain entry deliberately. For example, let \(b\) extend \(a\), then admit \(c\) with parents \(a,b\) while \(b\) supplies the tail. The stored trie can carry \(a\)'s earlier position on \(c\)'s own chain. Test all subsets involving these members.

### Cost assertions

Record the actual reach op-row and node-row fetches. Keep validation and history counters separate.

| Fixture | Required assertion for a complete map build |
|---|---|
| Empty frontier | \((0,0)\) |
| \(n\) members with empty roots | \((n,0)\) |
| \(n\) members sharing one \(t\)-leaf root | \((n,2t-1)\) |
| Linear creation chain and common grant | \((n,2n+1)\) |
| Wide join with two descendant heights | \((n,2m-1+(n-1)b)\) |
| Recorded 61-member join example | Predicted \((61,418)\) |
| Partial sharing | Exactly \((n,|\cup S_i|)\) against independent enumeration |
| Identical ancestry reconstructed from all creation witnesses | \((n,n^2+n+1)\) |
| Disjoint \(n\)-leaf tries | \((n,2n^2-n)\) |
| \(q\) admitted non-direct lookups following a build | Additional \((q,0)\) |
| Descending replay | \((n+v+m,N_L(F)+N_R(H))\), adjusted for documented shortcuts |
| All equal-height maxima using the adaptive path | Zero reach reads |
| Small frontier over a growing history | Demonstrate bounded fallback and no mandatory whole-history scan |
| Memory exhaustion during map construction | Exact old answer, no partial result, allocated capacity within budget |

For the proposed alternating strategy, test the read bound against both complete algorithms on the same set, including an overshoot test at a long path. For a budget abort, assert the actual extra work and maximum temporary memory separately.

The existing `Query::measured()` and `work()` can count the new traversal if every row and node goes through the same adapter. `QueryWork.probes` alone is unsuitable. `head_covers` does not increment it. The command-cut `membership` counter records logical calls. `ViewReplayWork.membership` currently records attempted covering heads. Both need supplementary fetch-level accounting for this comparison.

Evidence: `reach/disk.rs:344–397,447–456,509–513`, `store/command_cut.rs:71–129,247–267`, `store/view_replica.rs:350–369`.

### End-to-end differentials

1. **Maxima and anchors.** Compare witnesses, signed bodies, IDs, trial outcomes and receipts. Include redundant bases, a grant covering some or all heads, empty anchors, G9 boundaries and B5 rejection priority.
2. **Views.** Compare the exact fed ID sequence, visible content, control effects and resulting heads for both text and tree. Include invisible dependencies reached through visible operations.
3. **Replay.** Compare descending winners with today's ascending implementation and decoded direct-parent subtraction. Include equal heights, joins, cross-branch authorization edges and governance-only input.
4. **Contains and covers.** Compare empty, explicit-member, absent, unknown, held, parked and rejected IDs. Check branch-specific containment before any reduction.
5. **Undo and redo.** Reproduce the existing behavior with probe budgets of zero, one, the normal threshold and a very large threshold. Compare selected DAGs, R parents, level, previews, signed data and rejection order.
6. **Integrity and lifetime.** Repeat the same logical queries after reopen, ordinary rebuild, reverse-ready rebuild and recovery. Compare answers rather than node IDs. Inject missing heights, missing reach rows, missing nodes, invalid child order and invalid bit order on a repeated reference. Exercise trial rollback and ensure no map from the discarded trial can influence the next request.

The missing-height controls are particularly important. `crates/deve-ledger/tests/command/transaction.rs:473–518` already requires corruption for missing heights even in cases whose mathematical maxima are obvious. A pure map rewrite dropping all height reads would change that tested behavior.

## 10. Decision for the coordinator

**I recommend the frontier map as a cut-local, bounded optimization, with separate membership, incremental replay and maxima-only operations.**

The following claims are established:

- Stored node identity supports deduplication within a valid cut and index.
- A complete traversal can achieve exactly \(n+N(F)\) reach reads.
- Strict maxima are computable with one highest own member per chain and the literal trie entries.
- Descending replay is correct and can use the existing history index without buffering the history.
- The ordinary linear-tree fixture and the recorded wide-join construction both have substantially smaller traversal costs than their unfavorable pairwise comparisons.

The proposal should be corrected before handoff in five places.

1. Shared ancestry alone gives no near-linear bound on stored node sharing.
2. Building a complete map can lose badly to height pruning, direct membership and short negative paths.
3. The visited set alone can exceed the host's entire memory budget. G9 and request limits do not prevent this.
4. The view-load estimate omits the frontier's reach rows, and the replay kernel has a separate strict R membership contract.
5. The large-command path contains identifiable repeated encoding, hashing, grant decoding and allocation work. The existing measurements do not justify concluding that no algorithmic improvement is available.

The next design decision should specify the temporary-memory budget, the exact fallback, and the read-count guarantees for each caller. A latency cap on legal commands is a separate product decision.

The current P5-7 scope in `docs/work/2-p5.md:68` covers evidence and the specified diff constants. Implementing this change in `deve-ledger` and `deve-core` requires the proposed owner-approved scope extension, followed by the property tests, differential tests and cross-model review.
