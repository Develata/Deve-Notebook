# Phase 5 draft · Catch-up between two peers

**For review under D112.** This is an unsigned proposal and a finite
[model](../../experiments/sync-model/README.md). It changes no signed
text, product interface, acceptance row or storage format. Before
implementation the owner must accept the spec and the interfaces to
the host and ledger. Acceptance still follows Phases 2, 3 and 4.

## Problem

A peer holds an op `n5` under rules 2. Its only descendant `h3`
uses rules 3. A device upgrades to rules 1 and 2. From a bare
advertisement of `h3` the device cannot even name `n5`.
[Op v1 §A.7 and §F](1b-b5.md) therefore require the **sender** to
serve the closure its peer lacks, restricted to versions that peer
supports, dependencies first. See also the
[earlier fixture study](../research/2026-11-24-b5-fixture-model.md).

Keep [ADR 0019](../adr/0019-peer-symmetric-sync-and-sealed-compaction.md),
[ADR 0025](../adr/0025-op-v1.md) and [the v2 constraints](epochs-v2.md).
There is no deletion or sealing in this exchange. Reserve a separate
extension point for barrier rounds, manifests and archive receipts.
A receiver going through a relay makes the same exchange as a direct
neighbour, in each direction independently.

## Proposed exchange

Assume authenticated peers already permitted to exchange this repository.
Both pin the same `RepoId`. Recheck authority on reconnect. This is
separate from the [remote client's outbox and delivery proofs](remote-mode-gates.md).
Replica-local sequence numbers, device clocks, receipt times and host
delivery cursors do not identify facts across peers.

1. **Cut.** Agree on the source, receiver, repository, supported
   versions, page limits and a fresh conversation. Freeze the source's
   finite admitted set S at one committed point. Use L edges, from an
   op to its `parents` **and** `auth_deps`. Include repository ops.
   Advertise all maximal elements H of S as ordered, paged IDs, even
   when their bodies are in an unsupported version. Declare the head
   count and the exact number of data pages, including zero. Require
   the whole head sequence before
   skipping work. The receiver can skip this cut if it has **admitted**
   every head. A parked head does not suffice.
2. **Discovery.** The requester advertises its supported versions V
   and may supply a bounded Bloom summary of IDs it holds. It also
   asks each peer for exact IDs still missing from parked operations,
   in bounded pages. For each such ID the source reports whether it
   is admitted in this cut and supported by the receiver. Any positive
   answer is served in the order below. An unavailable answer leaves
   the dependency open. Repeat with every peer after an upgrade.
3. **Order.** Traverse all of S, then select the bodies with rules in V.
   Order by increasing (L height, `OpId`), with height zero at roots
   and one plus the maximum dependency height elsewhere. Use the whole
   cut to compute heights. Freeze the order and page boundaries. A
   concurrent append belongs to a later sweep. Each page respects
   both an item bound and a bound on the sum of the original frame
   lengths, even if every offered ID is requested. Every supported
   frame must fit individually. Stop explicitly on incompatible
   limits. No bound applies to the number of pages.
4. **Transfer.** If the summary answers absent on the whole page, the
   sender can send the ordered originals immediately. Otherwise it
   offers *all* page IDs for an exact request. Only in that path does
   the receiver compare IDs with durable records before asking for the
   missing originals in order. Direct delivery can duplicate an already
   recorded body if the summary is stale. An empty selection
   still completes this page. Without a summary always use exact
   requests. A positive hint can never suppress an ID from discovery.
   The sender checks that the request is an ordered subset of this
   page. The receiver checks the attempt, IDs, order, completeness and
   lengths, and submits originals exclusively through the ledger.
   A late reply carries its old attempt and cannot answer a retry.
5. **Progress.** One outstanding page. Advance at the receiver only
   after every page ID is durably recorded locally. Require every
   promised gap ID to be recorded by the declared end. A copy refusal
   cannot satisfy a missing ID. A successfully recorded body may
   still be waiting for a dependency. Neither a page answer nor a
   completed transfer certifies admission, eventual availability of
   an absent dependency, or an archive receipt. Preserve the author's
   body and the local first verified signature (B5 G10).
6. **Loss.** With both live participants and the same frozen cut,
   retain the receiver's next page across a connection loss. Retire
   the attempt and reconcile that page exactly, including after a
   lost final answer. Bind each attempt to the repository, the two
   participants and their live epochs, both version sets, the sweep
   (including its cut and limits), page number, direct or exact mode,
   ordered IDs and a fresh attempt identity. The experiment uses local
   epoch guards and opaque objects for the sweep and request. Checking
   identity there leaves the wire binding untested. A sender that has
   lost the cut cannot resume it. A previously sent reply
   may still reach the receiver before it learns this. After a restart,
   uncertain commit, incompatible negotiation or lost cut, open a new
   sweep with fresh heads and exact requests against the recovered
   ledger. Never trust a cursor detached from that ledger. An older
   consistent commit can survive recovery (D119). Repeating metadata
   is allowed. Already recorded originals need not be fetched again.

### Why a sweep suffices · candidate proof

Assume a finite acyclic admitted set, closed under L. Following
successors from any member must reach a maximal member. Thus
`closure_L(H) = S`, including the empty case. If H is included in
another admitted set, closure puts S in that set. Filtering H by
versions before this check breaks the example above. [S1](2-s1.md)
branch heads cover only tree and document parents. Its delivery rows
can be abbreviated or evicted. Neither alone supplies H or S.

Let T be all members of S with rules in V. For any two elements of T
related by a nonempty dependency path, height strictly increases
toward the descendant, even across excluded versions. Thus each
eligible predecessor is offered first. During a sweep without
receiver recovery, recorded originals persist. Induct on completed
pages. A direct page admits no gap in recording. An exact page
partitions into records already present and ordered requests. Both
paths verify receipt before advancing. The next page preserves all
earlier records. Retrying a partially committed page preserves this
argument. At the end all of T is recorded. If V has a hole, a member
of T can still be parked. Even when H is unchanged, adding support
requires new discovery.

Assume further that after some time the graph of participating
peers is finite, connected and fixed. The total set of originals is
finite, no one loses committed data and no more originals arrive from
outside. Every participating peer, **including every relay**, supports
each admitted op and its entire dependency closure. Assume finite
work for each local step, sufficient capacity, no holds, identical
admission decisions within B5's limits and repeated completed sweeps
in both directions on every link. The model assumes contextual checks
at stages 9–11 pass and stage 12 never holds a record. The product must
establish agreement on authority and revocation for the same causal
past before using this argument.
In this interval each original
admitted at one end has admitted dependencies there. Inducting on
height and using the B5 fixpoint and deterministic validity, the
other end eventually admits it too. Induct on a finite path to
each peer, then take the maximum over finitely many facts and peers.
This gives agreement on admissions, H and original authors. Two valid
signatures on a body may still leave distinct stored bytes. The claim
does not cover perpetual disconnects, a relay missing a required
version, a withholding peer, or the time to convergence.

Two limits matter even on a line of three peers. A rules-3 op can
stay parked at a relay supporting rules 1 and 3 if it depends on a
rules-2 op. The far end may already have that dependency. The relay
still lacks an admission it can advertise. Also, restarting from a
fresh sweep after every first page can repeat that page forever.
Meeting often is weaker than finishing sweeps.

## What must be resolved before building

- The experiment sorts an in-memory cut. For N admitted ops and E
  L edges, computing the heads and sorting for a sweep takes
  O(E + N log(N + 1)) work with expected constant-time map lookups.
  The cut needs O(N) additional entries. Only the reply payload and
  ID pages have the two explicit limits. With all Bloom answers
  positive the ID scan is linear. This is no 512 MB implementation
  claim. Specify a shared bounded-memory way to enumerate a committed
  cut, release every read transaction before network waits, and
  account for scratch space, cancellation and slow peers. A local
  per-DAG `seq` alone gives no global L order.
- Give the host a scheduling and recovery rule under which sweeps
  complete. State any minimum interval without a restart, or justify
  safe progress across restarts without trusting a detached cursor.
- Define framing, metadata and summary byte bounds, authorisation,
  expiry and exact stop/retry rules in the host agreement. The model
  assumes a valid advertised cut and checked framing. It cannot prove
  a peer disclosed everything. Local checks still govern every copy.
  Decide the D114(3) loading bound before a server accepts others'
  operations. The model supplies no resource waiver.
- Under D50, [S2](2-s2.md) uses admitted revocations for local signing.
  The owner still needs to decide the policy on a root-signed
  revocation missing dependencies. This experiment makes no signing
  decision. Multi-repository serving and display time are separate.

## Future acceptance

Run the [model checks](../../experiments/sync-model/README.md) now.
The following proposed names identify distinct obligations for the
later implementation and [roadmap](../roadmap.md) gates. Register them
with real surfaces and bindings then, under D61 and D86.

| Proposed row | Required evidence |
|---|---|
| `sync_resume` | One real source over both 16,384 operations and 16 MiB. Cut a page and its answer, reconnect, kill and reopen, verify the exact missing IDs and final persisted originals. |
| `sync_hint` | Force positives on an absent ancestor and on a complete page. Require its transfer, with dependencies first. |
| `sync_upgrade` | Reopen parked gaps, exchange with every peer, exercise `n2/n3`, isolated `n5`, and `n5` under `h3`. |
| `sync_agreement` | Static LAN and relay-only deployments. Supply competing bodies and reordered copies. Compare admissions, L heads and original authors on honest stores. |
| `sync_adoption` | Replay partial adoption and cross-device undo over real sync, comparing text, author and approver at each step. |

This draft does not close deployment, authentication, G4 export,
remote mode, or any of those five obligations.
