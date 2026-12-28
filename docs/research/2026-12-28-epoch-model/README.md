# Reclaiming old history · keep the replay, move the signatures

> Historical record. For current scope and status see [adr/0028-deleting-old-history.md](../../adr/0028-deleting-old-history.md).

**Take C2 to independent review.** Seal a named ledger cut and keep the complete local replay history.
The owner signs once all continuing writers have fenced their reads and writes.
A device can then remove old frames under separate, exact archive receipts.
After a seal containing a revocation, uses of that grant outside the cut stay off the main line.
The device can still edit and validate old positions with the archive offline.
C0 cannot do both on a cold miss. C1 can save hidden values, at a higher protocol cost.
None bounds the work of a cold load or saves the last archive's disk.
The proofs below are candidates. The searches cover finite products only.

| Question | C0 · fetch on demand | C1 · repaired tables | C2 · ledger cut |
|---|---|---|---|
| Agreement | none | anchor, DAG barriers, receipt, owner manifest | anchor, detached votes bound to the round and cut, owner manifest |
| Eligible suffix | all valid | ledger and edit pasts above the cut, anchor restriction, recursive | ledger past above the cut, recursive |
| Hot history | locators, states, cache | replay facts minus provably dead values | every replay fact and value |
| Offline | cold unit unavailable, new ops can wait | edit and judge by IDs, old isolated views may need archive | edit, judge and reconstruct old views |
| Late, revoke bound, horizon | none | yes | yes |
| Final archive release | can strand even current reads | loses exact rejoin and possibly old values | loses exact rejoin, retained text survives |
| Cost to a writer | archive on cache miss | stale replay can require rejoin | stale replay can reorder, must keep move log |
| Change from signed direction | drops mandatory seals and release guarantees | closest, more metadata than net changes | keep seals, relax replay stability, move evidence off DAG, give up net-only storage |

[Experiment design](../../../experiments/epoch-model/DESIGN.md) ·
[commands, counts, review-to-fixture table and negative controls](../../../experiments/epoch-model/RESULTS.md).
All statements about what to build are recommendations. No format or acceptance gate changes here.

## Small histories that decide the comparison

1. **One cold insert.** Evict the signed insert of a, restart without its archive, then insert b at position 1.
   C0 returns unavailable and pending. Fetch and retry give ab. No guessed text appears.
   A warm reader may see the cached version. A writer or remote client relying on a cold host cannot proceed.
   An honest receipt says who has the frame, nothing about their next uptime.
   Remove the last archived a and even a reachable archive cannot help. C0 must pin that input
   until a replacement exists or give up the cold unit. A local release policy alone cannot solve this.
2. **One grant.** Revoke g. A previously unseen insert x signed on g's old parents can arrive arbitrarily later.
   C0 applies it. C1 and C2 isolate it after a cut containing the revocation. If x was inside, it stays.
   A second live grant of the same key still works. A late parent with an otherwise current child tests recursion.
3. **Two different pasts.** Insert ab, then X at the start. A delete at 1 on ab sees X only via authorization.
   Its victim is b. If the cut includes X, C1 isolates the delete and C2 obtains Xa.
   For the tree, create and rename twice to sealed at heights 1, 2, 3. An edit reaching the cut only through
   authorization can rename at height 2. Reapplying it to the final node alone gives the wrong winner.
   C2 replays the moves and still reads sealed. C1 excludes the edit.
4. **The lag.** Insert λ and delete it in F1. Let U2 = F1. A writer undoes the delete through B2,
   before seeing M2. It can arrive after K2, qualify and restore the original λ. Dropping it at K2 loses text.
   With default horizons, K1 and K2 use ∅ and K3 can first use F1. An undone insert has the same trap.
5. **A mixed undo.** One intent inserts x and y, and u undoes both. A Revert of u sees a seal freezing x only.
   The result is y. The effective pairs are (u,x) and (Revert,y). Filtering frozen *targets* before the rights
   check would also let a caller with undo-own name another author's frozen control in a mixed batch.
6. **Quiet deadlock.** A votes for p. B has already shown concurrent x. B needs p+x.
   A's old predicate recursively disallows the replacement ballot because x lacks p.
   Retire the unissued round durably before replacing the promise. Do not ask that the anchor naming F be in F.
   Another failure is a valid-looking M with a dangling receipt dependency. M itself becomes late.
7. **Empty outbox.** The phone has a committed x absent from F. Checking only today's empty queue loses x.
   Conversely an ACK lost for an op already in F still needs reconciliation. A read-only host serving p+x
   to a writer fenced on p can roll the writer back to p. Test the writer's floor on *each* delivered event.
8. **A cold proposal.** A grant sees branch insert p. Every MAIN anchor sees no p. After three seals,
   a receipt reuses p without copying text. Both designs recover p with its original ID and author.
   The receipt identifies a different approver. A pending or declined piece is still a retention root.
9. **Corrected walk.** Delete b from ab, seal a, insert c before hidden b, undo the delete to get acb.
   The second frontier has just u. M1 is an ancestor of u. Encoding {u,M1} fails the antichain check.
   Rebuild the evidence with {u}. The cut grew by seven events. The test also makes the third seal.
10. **A vote for the wrong cut.** All writers vote for p+x after the remote ACK of x.
    Count only signer identities and the same set could seal p, making committed x late.
    The anchor must bind the named version too. An anchor can see xy and name just x.

## What has to stay true

[D6, D15, D26, D30 and D31](../2026-11-18-decision-log.md), [ADR 0017](../../adr/0017-signed-op-dag-ledger-with-published-crdts.md),
[ADR 0019](../../adr/0019-peer-symmetric-sync-and-sealed-compaction.md) and
[architecture §§4,6,7](../../architecture.md) fix named boundaries, causal stability, attribution,
owner sealing, explicit members, archive originals, reversible deletes, both rejoin routes and separate
repository authority for physical forgetting. D26 trusts the remote service for reads and settlement.
D30 protects durable outbox entries, freezes through Revert chains and restricts naming old versions.
D31 leaves v1's horizon empty and exposure unbounded. It requires a later version and spike 3 before release.
The [older claim](../2026-11-crdt/report.md) quantifies over continuations including new user actions.
The [r2 draft](../../work/1b-compaction.md) adds every-prefix checks, delivery equality, a particular
one-epoch policy and retention layout. Keep the stronger checks as research obligations.

**Definitions.** Fix a finite repository history of immutable bodies with unique IDs, each having a finite
acyclic past. Assume authentic signatures, a truthful durable archive, trusted remote services, atomic
durable steps, non-rollback issuance and signing records, and no unresolved fork or forget.
Use B5 validation relative to the operation, with fixed limits and fair retry when indicated.
Let L(o) be its strict ledger past over both edge sets, R(o) its strict replay past over own parents.
A version is an L-closed set of admitted events. A frontier encodes its ledger-maximal elements.
Apply branch visibility separately. In particular a proposal in a cut need never have appeared on MAIN.

Let F0 = U0 = ∅. For each k ≥ 1, Mk names a cut Fk extending F(k−1), with M(k−1) in Fk if k > 1.
There is no M0. Require U(k−1) ⊆ Uk ⊆ Fk, all versions. The experiment normally uses Uk = F(k−1).
Bk denotes a writer's barrier for Fk. Kk is a successful local replacement at Mk with receipts
for removed originals. In C0, K simply drops a receipted set. K never changes an operation ID.
Every control c uses H(c) = ⋃{Uj | Mj ∈ L(c)}. Compute actual covered IDs from R(c) once,
filter by H(c) per primary and compute effectiveness backwards as in [undo §§1–2,5,8](../../work/1b-undo.md).
Keep author, recursive capability level, reach, competing cancellations and exact delete targets
or enough facts to reproduce them. A horizon limits *future controls that see it*. It is no deletion permit.

For each valid o let E(F,o) hold inside F, and outside require F ⊆ L(o) and E for every direct dependency.
C1 additionally requires the cut's edit DAG projected to o's branch inside R(o) for edits and controls,
and a new anchor to cover F or alias a causal original. For both, D30 validity first requires coverage of
seals in the anchor's own past or the same branch and frontier as an original anchor identified in that past.
An earlier valid name arriving later can be isolated. Register eligible anchors by ID with reconstructible
views. A late anchor is readable in isolation given its history. Separate admission, epoch eligibility,
branch visibility, original custody and the reply to a specific delivery.
Reject bad structure or a bad signature before looking for duplicates. An unknown rules version
cannot enter the ledger. A verified new body with missing dependencies parks, one behind a capacity
limit can be held, and a cold miss can be pending. Reject invalid bodies before deciding applied
versus late. A known body returns duplicate with its current status. These are model responses.
The complete B5 envelope, resource accounting and error precedence still need implementation tests.

**Target.** For each candidate, every such history P at a successful reclaim, all finite continuations Q
including locally generated actions from either view, all arrival orders and every prefix q, compare
Obs(run(P,q)) with Obs(run(K(P),q)) using identity translation and the same choices of scheduling,
limits and faults. Require equality of every delivery answer and every constructed base, position and hit.
Obs contains ordered (CharId, scalar, author), placements, undoers and effective pairs with authors for
both DAGs, every registered anchor view and IDs of late and waiting originals under retrievable custody.
Exact export additionally needs the original available. A pending reply cannot stand for a decision.
Keep checking independent work even with a permanently absent parent. With complete evidence, space
and fair retry, require the same terminal result. Each side must preserve every stage-7 original.
The observation of historical export *availability* during outage would fail for every offloading design.

## Candidate proofs · plausible_but_unaccepted

**Cut lemma.** For either sealed design and every installed F, E(F,o) outside F is equivalent to satisfying
its direct floor tests at every point of ({o} ∪ L(o)) ∖ F. Expand the recursion in topological order.
Closedness prevents escaping F through an ancestor. This gives a unique, dependency-closed eligible set.
Require every new cut to be eligible under its predecessor, and every required evidence event including
the seal itself to qualify under its own cut. C2's sole direct dependency is the MAIN anchor with exactly F
as its past, so the latter check follows. A proposal head may require a visible repository head above it.

This explains three simplifications. The single edge removes a separate DAG proof for every vote
and rules out dangling evidence by construction. Detached votes must still bind this repository,
predecessor, round and cut. Checking custody only where bytes are actually removed suffices if each
holder remains liable until handover. Finally, replay stability is a precondition for move-log truncation.
C2 gives up that option and can evaluate even a pre-cut parent view. The two-pasts example shows
why this same simplification would be unsafe with a final tree alone.

For all F ⊆ G along a valid chain, E(G,o) implies E(F,o). For adjacent cuts, ancestors in G pass by
the new-cut check. Outside G, ledger containment weakens, and for C1 so do replay containment
and anchor coverage, assuming monotone branch projection on growing versions. Iterate. Thus a late
operation cannot be washed back in. If F contains a revocation of g, any eligible use outside F
would see that revocation in L, contradicting B5. The argument is per grant, with no time bound.

**Writer lemma.** For every honest uninterrupted member, demand that all previously shown and committed
ordinary IDs be in F before voting. Keep unpublished round evidence private. Serialize the vote, persistent
floor and subscription transition against signing and outbox insertion. Require E(F) after that point on
writes and reads, including reconnects. At installation all old IDs are in F and subsequent ones satisfy E.
Assume every such member is counted by signer, covering every device using it, with no unresolved
outbox or composition at the vote. Require a new signer to reconcile before displaying current work.
A replacement rechecks inclusion and durably excludes issuance of the old round first. Induction over
votes and installations preserves every such ID. It does not prohibit edits hiding text. A suspended writer,
unfenced mirror or newly restored backup is outside this guarantee. A returning key starts a reconciled
generation, retaining the old generation's late material separately.

**Conditional progress.** Assume a fair coordinator, final fixed membership, finitely many ordinary
events and retries introducing new work, no forks, complete available evidence for eligible work,
settleable requests, finished compositions, representable cuts, sufficient space, all required parties
online and upgraded and no further failures. Each failed prepare on new ordinary work strictly grows
the proposed closed set. Carry over superseded private dependencies only if needed by ordinary work,
and do not count fresh round messages as missing work. Eventually the finite union is available.
With a usable anchor signer, each vote, issue and publication can complete. C1 also needs an archive.
Never wait for this round to edit on a healthy installed or prepared base. If the owner goes away
the floor persists and reclaim waits. No progress bound follows during partitions or constant writing.

**C2 equivalence, conditional on the representation.** For every P above, suppose the hot columns
losslessly determine both edge sets, payload semantics, roles, branch, ID, intent and validation facts
of every past event. Retain request state, verification status, counters, custody locators and all pending
frames. Every query for replay, duplicate, version, rights or validity then factors through those data.
For an alternate signature on a known ID check the delivered copy. A fast path for the kept signature
can always use the same check. Recompute pasts, control relations and views from the retained facts.
Induct on q. Equal input and related states give equal checks, hence equal answers, updated facts and
classifications. Parent release iterates in the same order. A user action sees equal ordered IDs and
therefore selects equal parents, positions and victims for the same choices. A checked root replacement
preserves the relation, as does restart under the atomicity assumption. This also establishes composition
over any finite number of reclaims. This sufficiency argument does not establish a particular disk codec.

**C1 value lemma.** In the one-branch case for k > 1 every eligible exterior control sees M(k−1),
so no such control can affect a primary in U(k−1), directly or by cancellation.
For k = 1 the stable set is empty. A scalar from a stable insert, either undone at Fk or masked
there by a stable active delete, stays invisible in every eligible extension containing Fk.
Keep its identity, structural position and every delete cause. Old validation uses lengths and IDs.
Keep values used by any registered anchor or other root. Each eligible new anchor covers Fk or
references an existing view. Thus no such read requires the omitted value. The experiment stops
further value eviction on any proposal history. The lemma does not authorize arbitrary new
back-references, offline historical export, tree-log truncation or D96 partial adoption.

**Custody and forget.** For every deletion atomically recheck the whole predecessor chain for known
siblings, verified snapshot, tail generation, pins, segment reachability and receipts for exactly the
originals lost locally. By induction every acknowledged tail stays reachable and each removed original
still has a durable holder if handover includes side status and intervening additions. The old holder
remains responsible until then. A cut digest over IDs alone cannot distinguish two valid kept signatures.
If the final original is explicitly forgotten, exact signed rejoin for it is impossible by definition.
Deleting one archive's copy cannot revoke bytes already copied by an offline peer.

**Proof debt.** No independent verification. Serious gaps for an end-to-end claim include refining atomic
steps to redb and devices, freshness witnesses, large or adversarial cuts, reader pins, branch changes
under partial adoption and the joint scheduling of remote writers with restore and custody handoff.
No theorem here covers all product histories. Reject C0 for the combined promise.

## Counts and cost, without new measurements

The [search record](../../../experiments/epoch-model/RESULTS.md) gives the bounds and every control.
The two-seal subset searches joined 1,024 and 4,096 states for C1, 16 per configuration for C2.
Detached votes account for the smaller DAG. They still have to be collected. Separate durability
products checked 181 and 205 states with restart at each. For each sealed design and each of two
successive rounds, a quiet replacement race visited 57 and 261 writer records for two and three
voters respectively. Every path ended with the wider cut installed. All six choices of design and writer count
ran 720 tail orders each. Each design ran 128 seeded histories of 80 actions. The independent judge
rebuilds from raw accepted events, with 149 small v1 prefixes compared to the reference kernels.
Admission is shared and has explicit outcome fixtures. These products do not exhaust their interleavings.

Here is one countable layout hypothesis for a non-archive device. Keep S1's ops table, indexes and
requests fixed. For a text insert or delete with k direct edges and b inserted UTF-8 bytes (zero for
delete), [B5 A.3/A.6](../../work/1b-b5.md) gives 141 + 32 for Doc + 32 for grant + 32k + 8 + b
body bytes. Add 4 framing and 64 signature. [S1 §3](../../work/2-s1.md) adds a 41-byte key and
one record byte, totaling **323 + 32k + b**. Keep the key and record byte plus 32 for OpId and
32 for exact archive identity. Assume all fields implied by the existing header can be reconstructed.

* C0 keeps those 106 bytes. It frees 217 + 32k + b, including all scalar bytes in cold inserts.
* C2 adds signer, author, grant, intent (112), two counts (8), edges (32k), payload (8 + b).
  It keeps 234 + 32k + b, saving **89 bytes per old text row**. Deleted scalars keep 1–4 UTF-8
  bytes, implicit original offsets and every delete relation needed on replay.
* C1 starts there. For an insert of z scalars with d omitted bytes, one possible omission map saves
  d − 4 − ⌈z/8⌉ more bytes if positive. A deleted one-byte single insert saves nothing extra.
  Omitting an 80-byte ASCII burst saves 66 more. Tombstones and victim identities remain.
* These are alternative stored representations from which indexes can be rebuilt. The Rust model
  keeps derived sets in memory. Materializing each (control, primary) or (delete, range) pair on disk
  could exceed all these savings. Frame costs for other kinds follow the same envelope with the
  corresponding target, grant and payload. No saving assumed for governance, permanent views or tail.

[Recorded cold reads](../2026-12-22-stale-base/counts.md) give 166,296 S1 and 160,700 C2 trace rows.
At that many eligible text rows the column saving is 14,800,344 and 14,302,300 bytes respectively.
For an illustrative year at 100 such rows per day with the last 30 days hot, 33,500 rows qualify.
At k = b = 1 the old rows occupy 11,926,000 bytes. C0 saves 8,375,000 and C2 saves 2,981,500.
C1 adds only eligible value savings. No workload distribution is assumed. Net savings can be zero
or negative after indexes, votes, receipts, new anchors, checksums, temporary copies and page overhead.
The archive keeps the originals. Shared storage may save nothing for a single-device owner.

On 512 MB, S1 keeps the tree resident and replays cold documents. Removing signatures gives no
asymptotic reduction in either. The [load study §2.4](../2026-12-27-load-work/README.md) reports
51,025,208 bytes for 2,000 sibling deletes over 2,000 inserts with one unrelated root, versus 473,132
without that root. All three designs can still replay the expensive shape. A verified warm snapshot
could save startup work if it actually replaces replay. Count cold starts, range visits and peak
coexistence separately before promising that. Keep memory stops and load work as separate gates.

## What transfers from published work

* [Baquero, Almeida and Shoker, Def. 3](https://gsd.di.uminho.pt/members/cbm/ps/crdtOpsMiddleware.pdf)
  quantify over future deliveries at one node. A silent writer defeats inference from other writers alone.
  Here only eligible future ledger work is above the cut. Raw arrivals can still be concurrent.
* [Eg-walker §§3.5–3.6](https://arxiv.org/html/2409.14252v1#S3.SS5) clears derived state relative to a
  graph that can be replayed. A concurrent arrival can destroy criticality. Its deleted-state shortcut
  cannot justify durable un-delete. [Move-op §3.7](https://martin.kleppmann.com/papers/move-op.pdf#page=7)
  needs future timestamps strictly above the truncation point. Even C1 must rule out changes to older
  moves through undo, skipped cycles and adoption before using that shortcut.
* [Loro shallow snapshots](https://loro.dev/docs/tutorial/encoding) exclude updates concurrent with
  the starting version. [Yjs](https://docs.yjs.dev/api/y.doc) requires disabling GC to restore old content.
  [Automerge repository storage](https://automerge.org/docs/reference/under-the-hood/storage/) groups
  history for transfer and storage. None supplies this project's signed custody and undo contract.
* [Treedoc §4](https://www.cs.cornell.edu/projects/ladis2009/papers/letia-ladis2009.pdf) gives lagging
  sites a catch-up path across core restructuring. Here ID translation would also have to preserve
  authors, signatures, pending approvals and effective controls. Keep identity translation.
* [Castro and Liskov](https://pages.cs.wisc.edu/~remzi/Classes/739/Fall2018/Papers/p398-castro.pdf#page=13)
  discard log entries after a proved checkpoint of an ordered replicated service. There is no corresponding
  ordered quorum here. [Git partial clone](https://git-scm.com/docs/partial-clone) separates promised
  objects from damage. Borrow that distinction for C0, with explicit unavailability on a miss.

## Decisions requested from the owner

1. **Is stability of the eligible ledger enough?** I recommend C2 for the first prototype.
   Keep D6's named boundaries and D15's owner seal. Interpret stability over eligible extensions only.
   Amend ADR 0019's hot net-change layout to permit retaining replay. If D6 requires stability in
   each edit DAG, that condition would need to change too. C1 retains the stronger floor and
   offers value reclamation, at the cost of extra rejoin cases. Neither demonstrates a general
   net-only representation. Keep that gate open.
2. **Should custody be separate from agreement?** Yes. Keep signed archive receipts, detached from
   the op DAG as are the votes. This changes the proposed B4 kinds and needs approval under D30/D31.
   It allows a seal while the archive is away, with eviction still blocked. Keeping C1's DAG evidence
   makes auditing simpler but needs archive participation at seal time. Never waive the writer fence.
   For D30 I recommend judging a first name against the seals in its own past. In C2 an anchor
   concurrent with M can therefore name an old view if it already sees F. If the owner requires
   isolation even then, keep C1's extra naming restriction in C2 at the cost of more late anchors.
3. **How far may U advance?** Default to the previous cut, capped before unresolved pieces including
   declined ones. Reject new declines below H instead of silently recording an ineffective decision.
   An old dispute can pin undo indefinitely. Use separate rules increments for adoption and sealing
   if Phase 4 ships first. Budget two upgrade boundaries and confirm the version numbering under D31.
4. **What does forget buy?** Start with explicit per-repository release of named archive originals,
   never a privacy erasure claim. Require a durable tombstone and disclose the loss of exact rejoin.
   Prefer refusal while any required root or recovery claim depends on them. Strong erasure would
   require a different product promise about peer copies, anchors and retained semantic columns.
5. **How should a remote writer recover?** Keep the old base and edited result, or equivalent material,
   durably until exact settlement or a reviewable proposal exists. This increases the outbox budget.
   If neither survives and the archive is away, display waiting. A positional delete alone is insufficient.
   On a fork or uncertain backup withhold current service until external reconciliation, at an availability cost.

## Work implied elsewhere

* A manifest needs the root identity, predecessor, anchor, canonical cut, horizon and evidence binding.
  An alias needs original ID and equal frontier. C1 also needs barrier and receipt events. C2 needs
  checked detached signer votes and a custody inventory binding exact originals, side status and deltas.
  Decide bounded representation for many writers and heads before defining bytes.
* Offline schema 2 migration (D86) reads primary frames unchanged. Preserve S1 request chunks,
  pending frames, admission counters, authority and control queries. Separate cold locators from damage.
  Validate new roots before switch and recheck reachability per batch. Respect [D119/D138](../../work/2-damaged-store.md).
  Preserve external-file bases, old reader pages, comments, cursors and proposal sources as pins.
* [Sync](../../work/5-sync.md) needs capability negotiation, prepare/retire, votes, seal evidence,
  paging cold originals and side handoff. Recompare after reconnect. Neither a Bloom hint nor a cursor
  proves custody (D142). [Transport membership](../../work/5-sync-authority.md) can expire by clock.
  Ledger membership changes by signed facts. Respect revocations first, completed grant batches,
  renewed MAIN access for returning devices and display-only received times (D153/D154).
* [S2](../../work/2-s2.md) and [ADR 0024](../../adr/0024-remote-client-mode.md) need the durable
  signer floor, ACKed IDs, pinned subscriptions, whole-request recovery and proposal status.
  Include agent keys held by a host even when agents write directly to MAIN (D150).
  [Adoption](../../work/adoption.md) still needs cross-version tests with actual Decline ranges.
  A v1-only device refuses unknown versions and cannot render descendants. It can inspect its verified
  prefix. Upgrade every active writer or explicitly end its grants before the first seal.
* Independent review, owner choice, a spec, spike 3 on a prototype and then real sync are still due.
