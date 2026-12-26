# Phase 5 draft · Catch-up between two peers

**Unsigned proposal under D112.** Follow admissions while connected.
On reconnect, compare heads once, find a common past and reconcile the
remainder. On a single-branch parent chain missing only its supported
tip this takes one head, at most one probe and one original. The
cost of wide heads is separate.

The [experiment](../../experiments/sync-model/README.md) compares this
with the original sweep. All proofs below are **candidates** pending
independent review. Signed text, gates, interfaces and storage stay
unchanged. Product work waits for owner sign-off. Acceptance
still follows Phases 2, 3 and 4.

## Cuts and assumptions

Run each direction independently, including over a relay. Authenticate
the two peers, pin the same `RepoId`, check authority and negotiate rules
and limits anew on connect. Assume honest complete answers, unique body
IDs, sound ledgers, adequate space and no loss of recorded data within an
attempt. B5 judges every copy locally. A peer withholding a head cannot
be detected from this exchange alone.

Use [B5 §A.7 and §F](1b-b5.md), [ADR 0019](../adr/0019-peer-symmetric-sync-and-sealed-compaction.md)
and [ADR 0025](../adr/0025-op-v1.md). Keep all originals. Reserve barrier
rounds, manifests and archive receipts for [epochs v2](epochs-v2.md).
[Remote client delivery](remote-mode-gates.md) has its own contract.

- Write `x ≤ y` when `x = y` or a path from y through `parents ∪ auth_deps`
  reaches x. This is L, including edges between DAGs. Write `↓X = closure_L(X)`,
  including X itself. Assume a finite acyclic history at each cut.
- S and A are the source's and receiver's committed **admitted** sets.
  Each is downward closed by B5 stage 7. R is the receiver's set of
  **recorded** originals, including parked, held and recorded rejections.
  `A ⊆ R`. R need not be closed. V is the receiver's supported rules set.
  Put `T = {x ∈ S | rules(x) ∈ V}` and `d = |S \ A|`.
- The transfer obligation for every such pair is to leave every member
  of T recorded, serving missing eligible predecessors first. An
  admission claim needs further hypotheses (§6).

## 1. The cut and the live suffix

In **one committed source read**, take the covers of §2 and the local
delivery position `(generation, n₀, fpₙ₀)`. Freeze S by its covers.
Finish §§2–5 for this cut before advancing to that position. A concurrent
append belongs to the suffix even if its height is smaller than every
height just sent.

Use [S1 §§3–5 and errata](2-s1.md) and [S2 §§5.1, 5.3](2-s2.md) locally.
Only a transaction with **first admissions** gets a number. Include
requests, delivery batches, limit raises, all fixpoint wake-ups, repository
ops and invisible changes. Pure duplicates, receipts, waiting, parking
alone, rejection alone, alias changes and zero-op successes add nothing.

1. Validate the source instance, generation and prefix at n. Require
   `evicted_through ≤ n ≤ tip`. At the lower boundary use `fp_evicted`.
   At the tip wait for more work. Otherwise read the full contiguous
   row `n + 1` under the same validation. Use S2's fingerprint over the
   previous fingerprint, boundary and **all** ordered first admissions,
   including unsupported ones. The generation seed covers no rebuilt
   history. A rebuild can have nonempty S at number zero.
2. Take that row's IDs in admission order, then restrict to V. Use exact
   paged offers (§5), even for echoes. A peer that supplied an original
   already has its record and requests no body. Keep no extra per-peer
   origin set. A filtered-empty commit still requires a checked end.
3. Advance only on completion (§7). By induction on contiguous rows,
   every supported predecessor was covered by the initial cut, an
   earlier row or an earlier position of this row. The prefix belongs
   to this source alone. A receiver cannot recompute it from filtered
   replies, and peers never compare their commit numbers.

An abbreviated row advances the eviction boundary even if its header
survives. A position before it, a missing suffix, prefix mismatch, position
ahead of tip or new generation requires a fresh cut. Never invent an empty
row. A store error stops the attempt. A slow catch-up cannot pin the cache.
After either recovery, a lost cut, uncertain commit, disconnect or change
of support, retire the session and reconnect from the actual ledgers.
Ordinary open may retain delivery rows. Rebuild starts a new generation.
Recovery may lose a confirmed commit (D119), or a restore may reuse its
number. Keep **no persistent peer cursor**. After upgrade rediscover with
**every** peer even if the heads appear unchanged.

`Reader::delivery_commit` gives the relevant local transition.
A Phase 2 branch subscription omits scope and data needed here. Neither
its cursor nor the discardable delivery cache supplies S.

## 2. Compare DAGs

For every source target g (each document, tree, repository), write
`S_g` for its slice. Supply a cover `max_L(S_g) ⊆ H_g ⊆ S_g`, with L
restricted to those endpoints **after** taking paths. Use all branches.

- For documents and tree take the union of raw S1 `heads` rows by
  target across every branch, including proposals without local aliases.
  A row is removed only when another admitted op on that branch
  names it as a parent.
- For the repository scan its admitted `history_order` in increasing
  height. Insert each ID and remove its direct repository dependencies
  of either kind. Every removal witnesses a larger repository op. This
  cover, used by the model, can retain extra IDs when a path leaves and
  returns. The existing exact alternative is
  [`repository_heads(cut, None, false)`](../../crates/deve-core/src/version.rs)
  (`A_tip`, including anchors). Governance-only heads miss anchors.
  S1 has no repository `heads` rows. Charge the repository scan (§5).

Send a counted directory and counted, strictly ordered ID pages for each
target, including opaque versions. Require complete streams and explicit
ends, including zero. Match by ID against A. A target proceeds exactly
when some source head is unadmitted here. A receiver with extra local
edits may skip this direction. The reverse direction checks its own cut.

**Candidate proof.** From every x in a finite slice, moving to strictly
larger elements of that slice terminates at a maximal one. Hence
`S_g ⊆ ↓H_g ⊆ S`, and `↓(⋃ H_g) = S`, also for empty S. If
`H_g ⊆ A`, closure gives `S_g ⊆ A`. The converse follows from
`H_g ⊆ S_g`. Neither R nor a version-filtered set of heads suffices.

## 3. Find K without a stored cursor

Ask only “is this ID in A?” Start K with **every** admitted head,
including those of skipped targets. Mark all heads seen. If A is
empty the receiver can say so and stop the search. Otherwise start
one walk at each unadmitted head with stride 1.

In one round expand each outstanding negative once, in ID order. Claim each
fresh vertex as seen immediately, across all walks. Stop an arm before a
seen vertex or a skipped target. The walk that claimed the vertex owns
its continuation.

- With zero dependencies stop. With two or more, probe every fresh
  direct dependency. Start each negative answer at stride 1.
- With one dependency follow up to the stride in edges, stopping at
  the first root or fork. Probe just the fresh endpoint. On a negative,
  double the stride for the next round. If the arm met an earlier
  claim, it needs no probe.
- Add every positive to K and stop there. Batch each round's distinct probes
  in bounded pages, get one admission bit per ID and stop when no work
  remains. Never infer an admission for the interior of a jump.

Put `C = ↓K`, `D = S \ C`. Each peer can test C locally. Only
`D ∩ T` enters data pages. Receiver heads alone can miss the shared
base of two new siblings. Sampling positions of one total order can
miss a whole parallel arm.

**Candidate bounds.** Let N be |S|, H the number of advertised IDs,
and b the ID page limit. Excluding the initial head exchange, there are
at most d nonempty adaptive rounds. Each expands at least one distinct
member of `S \ A`. The total P of probe IDs satisfies

~~~text
P ≤ min(N − H, Σ_{x ∈ S \ A} |parents(x) ∪ auth_deps(x)|).
~~~

An expansion spends at most one probe per direct edge. Even serializing
probe pages takes at most `Σ ceil(Pᵢ/b) ≤ P/b + d` request/reply pairs.
On a single parent chain with d missing and just one head, distances
from the tip are 1, 3, 7, … (clipped at the root), so at most
`ceil(log₂(d + 1))` probes and rounds. Repeated forks can
take linear rounds. There is no history-size refusal.

**Why the residual is small.** Since `K ⊆ S ∩ A`, closure puts C in
both sets. Thus `S \ A ⊆ D`. With A empty, D is S. Otherwise every
member of D was seen. Starting from the heads, every edge out of a
seen vertex in D reaches a claimed vertex or a covered target. This
holds also for every interior vertex of a jump, which has one dependency.

Start a run at each unadmitted head or negative probe immediately
after a fork. It owns that start and the fresh vertices of its
consecutive unary jumps, up to a root, fork, positive or overlap.
These runs are disjoint and cover D. Positive heads and positive
probes directly after forks are in C and need no run. If a jump's
endpoint is unadmitted, every vertex back to its start is outside A
by closure.
Only the last jump can add members of A to D. For its stride
`s = 2^j`, the run has already claimed `1 + Σ_{i=0}^{j−1} 2^i = s`
vertices outside A (just the start for j = 0). It adds at most s fresh
vertices, also if it stops early or meets another run. Charge these
possible extras to that run's distinct missing vertices. Hence
`d ≤ |D| ≤ 2d`. This bounds data candidates independently of Bloom.
Here d counts absent admissions, which can include parked records
and opaque versions. H is separate. N concurrent roots can require
N head IDs.

## 4. Bloom chooses how to send, never what to omit

The receiver summarizes exactly `R \ C` with a fresh random salt for
each exchange that needs data discovery. This includes recorded originals
outside S. Since `R \ C ⊆ (R \ S) ∪ D`, there are at most
`|R \ S| + 2d` IDs to summarize. The model uses
16 salt bytes, seven positions and `ceil(10m/8)` bitmap bytes for m
IDs. Empty means zero bitmap bytes and every lookup negative. Above
the bitmap budget (model default 64 KiB), stop collecting and select
**exact offers for all candidates**. Never send a truncated summary.
Bound its envelope separately. Salt reduces correlation across retries.
The proof uses no false-positive rate.

For every x in D in increasing L height, mark x direct if the summary
answers negative. If the receiver also certifies `R = A`, propagate the
mark to every successor in D, including through unsupported versions.
Then filter by V. Reconcile **every** unmarked eligible ID exactly at
its place in the order. An all-positive filter gives a full exact pass
over the eligible residual. A stale negative can cost a duplicate.
Neither answer puts an ID into K.

- With a faithful filter a negative in D implies absence from R.
  If R is closed, no successor can be in R either. This is the
  successor rule of [Kleppmann and Howard §5.3](https://arxiv.org/pdf/2012.00472#page=9).
  If a child is parked while its parent is missing, propagating the
  parent's negative can resend that child. Disable propagation with
  any non-admitted record. This is conservative even for unrelated
  rejections.
- Sending negatives first and repairing positives at the end can send
  a child before its falsely positive parent. Checking heads alone
  after that also fails when the only head is opaque. With
  `n5 (rules 2) < h3 (rules 3)` and V = {1, 2}, the source follows L
  through h3, tests K and offers n5 if missing, even on a positive.
  A hole in V can leave a supported successor parked.
- **A5 control.** Give the receiver a separate edit outside C. Force
  a false positive on a missing minimal member of D with no negative
  below it, and a negative on its child. Require the parent's exact
  request and original **before** that child. A positive above a
  negative could be sent anyway and would miss this failure.

## 5. Ordered transfer and its cost

Use S1's full height `h(x) = 1 + max h(dependency)`, with roots at
zero. Merge the differing DAGs by increasing `(h, raw OpId)`. For every
strict L path, including an authorization edge from X to Y, height
increases toward the descendant. Filtering the final order preserves
that inequality. Independent per-document sends or a merge by local
`seq` can invert it.

1. Split consecutive runs of the same mode into pages, bounding both
   items and total original frame bytes even if all are requested.
   Require a legal individual frame to fit, else stop explicitly. Freeze
   the plan and declare its page count, including zero. Page counts
   have no policy cap. Direct pages carry originals. Exact pages offer
   all their IDs. The receiver requests just those missing from durable
   records. The sender checks an ordered subset. An empty answer is legal.
2. Bind the repository, both participants, epochs and version sets,
   direction, cut or commit position, limits, page, mode, ordered IDs
   and fresh attempt. Verify sequence, lengths, order, completeness
   and end. Retire failed attempts. A late reply cannot satisfy a new
   request. A reply sent before a source restart can arrive before the
   receiver learns of the restart. Retry uncertain pages in a still-live
   cut exactly. After loss of the connection use §1.
3. Pass originals only through the ledger, preserving author and first
   verified signature (G10). Advance the contiguous recorded prefix
   only after every slot is durably present. A copy refusal or an
   unrecorded failure cannot fill a slot. Recheck heads for admission
   separately. Report unresolved versions, holds or other admission
   gaps. A completed record transfer promises neither admission nor an
   archive receipt.

**Candidate proof.** C is already recorded. In each exact page the
records already present and the checked requested originals cover the
page. In each direct page all originals are checked. Induct on completed
pages with records persistent over the attempt. Thus at the checked end
`T ⊆ R_final`, even if every Bloom answer was wrong. The order argument
applies to all eligible predecessors still needed.

**Missing dependencies.** Drop the separate gap question from this
protocol. For any missing ID that a source could answer positively,
`x ∈ T \ R`, so `x ∉ C` and its DAG cannot be skipped. It is already
served by this transfer. An unavailable ID stays open. Keep the explicit
question in the signed [B5 §F rules-version fixture](1b-b5.md) and the
baseline model (see the [fixture study](../research/2026-11-24-b5-fixture-model.md)).
Test `n2/n3`, isolated `n5` and the negative peer on
upgrade. A peer's answer cannot stand for all peers.

### Local work and memory

- At capture, copy the target covers and delivery position together.
  At the receiver freeze A likewise and take the IDs in `pending_frames`
  up to the summary limit plus one (overflow forces exact mode).
  Later short reads test membership against the frozen covers even
  after appends. Use current records to avoid redundant requests.
  Release every read transaction before waiting on a peer or credit.
- [S1 §7](2-s1.md) gives inclusive L membership. For a chain the
  largest position among the **full** tries of K, including each
  member's own position, describes the covered prefix. There is no
  `(chain, position) → OpId` index. Nor is a per-DAG `seq` a chain
  position. The tries alone cannot enumerate the remaining IDs.
- Walk back from uncovered heads, stopping at C by membership probes.
  Deduplicate and order the residual keys using S1 heights. The model
  sorts runs in memory. A bounded alternative scans `history_order`
  per differing DAG, selecting members of the frozen S outside C.
  Merge q ordered runs with **O(q) keys** and O(log(q + 1)) comparisons
  per emitted key. This alternative can read every row in those DAGs
  even for a small difference. Repository cover construction can also
  read the whole repository-target history.
- The heap alone understates memory. Charge heads, K, walk claims,
  propagation marks, ID batches, summary and credit windows separately.
  The search needs O(H + P + d) ID entries (with empty A bypassing
  probes), plus the current decoded dependency list. A full set of
  marks needs O(d) entries. The model's lazy closure oracle can also
  materialize O(N) source entries and O(|A|) receiver entries.
  For product, page or spill wide sets and sorted runs to budgeted
  disposable scratch. Share the frozen cut across readers where
  possible. Bound staging per connection and globally. Cancel and
  release on timeout or quota exhaustion, with an explicit retry from
  ledgers. No 512 MB claim follows from this model.

## 6. Repeated interruptions

**Counterexample.** On the chain 1 through 8 let A = R = {1, 2, 3}.
Head 8 leads to probes 7, 5, 1, so K = {1}. With one slot per page
and positive hints the first page, ID 2, needs no body. Disconnect
after that answer every time. Even full support gives no progress.
Admitting 4 would still give the same K. Losing the last confirmed
write on each recovery can also undo every gain.

**Sufficient condition and candidate proof.** Fix a finite S. Assume
the receiver supports all of S, identical validity on the same causal
past, a settled B5 fixpoint within limits, no holds, no losses across
reopens and honest fresh summaries or exact fallback. Consider one
link without competing writes. While any member is missing, repeatedly
allow discovery, credit, any empty answers and the **first original**
through its durable local commit. No complete sweep, final answer or
persistent cursor is required.

The first such body is absent from R by §4 or an exact request. The
least unresolved operation in the send order has all dependencies
admitted. If already recorded it would have been admitted by the
fixpoint. Thus the first body exists and admits, possibly waking more.
The nonnegative integer `|S \ A|` strictly decreases, giving at most
its initial value in such intervals. Of `m = |D|` slots
at most `m − d ≤ floor(m/2)` can precede the first missing one.
Even with arbitrary hints a connection reaching the first
`floor(m/2) + 1` slots suffices under the other hypotheses for d > 0.
Neither argument guarantees progress through arbitrarily short contacts.

For a finite connected fixed graph after writes cease, assume a finite
total history, no data loss, the same support and validity conditions
at **every** relay, and fair service in both directions of each link.
With competing deliveries use completed cuts or the slot condition
above. Admissions can grow only finitely often. At a stable state any
unequal adjacent sets would force a further admission in one direction.
Hence admissions, L maxima and original authors agree. Kept signatures
can differ. A relay supporting {1, 3} may park a rules-3 child of a
rules-2 parent forever, even when the far end has the parent.

## 7. Credit is independent of completion

Apply [S2 §5.4](2-s2.md)'s accounting per direction. Charge **all**
encoded data bytes, including envelopes, IDs, summaries and part
metadata. Require `in_flight + message_bytes ≤ W` before sending.
Permit multiple pages within credit and bounded staging, with ordered
delivery. Split oversized messages into checked parts or refuse
incompatible limits. Keep a small independent bounded channel for
credit, stop and reset.

A cumulative consumed-message acknowledgement after validation and
staging returns credit by the sender's actual sizes. Old or duplicate
acks return nothing, ahead-of-send acks fail. Only a separate matching
completion after all pages and the checked end moves the source position.
A commit larger than W would deadlock if credit waited for completion.
Losing that completion can repeat work safely.

## Owner decisions before product work

1. Approve the all-target cut and original-frame read boundary with
   the ledger and host. Prefer existing membership probes and bounded
   scratch first. Require evidence of scan cost before adding any
   derived index. A branch subscription alone cannot supply this cut.
2. Confirm the record-based Bloom scope and ordered exact repair.
   Keep the gap question only in the B5 fixture. Keep A5 unchanged.
3. Agree on framing, authority renewal, parking, fair scheduling,
   cancellation, resource budgets and the D114(3) loading bound before
   serving other peers. Start with byte credit and disposable session
   state. Retain D50's admitted-revocation rule for local signing
   pending a separate decision on a root-signed revocation missing
   dependencies. Multi-repository serving and display time remain open.

## Future acceptance

Run the [model checks](../../experiments/sync-model/README.md) now.
Register these proposed rows with real surfaces under D61 and D86
when implementing the [Phase 5 gates](../roadmap.md).

| Proposed row | Required evidence |
|---|---|
| `sync_resume` | One real source above both 16,384 ops and 16 MiB. Interrupt pages and answers, kill and reopen, check persisted originals and missing hashes. Include live eviction, rollback and a commit larger than credit. |
| `sync_hint` | Force §4's minimal false positive and an all-positive page. Check exact repair, causal order, a fresh salt and bounded fallback. |
| `sync_upgrade` | Reopen parked gaps, contact every peer and exercise all three B5 cases in §5. |
| `sync_agreement` | Static LAN and relay-only deployments, competing and reordered copies. Compare admissions, L heads and authors. |
| `sync_adoption` | Partial adoption and cross-device undo over real sync. Compare text, author and approver at each step. |

These checks leave deployment, authentication, G4 export, remote mode,
A6 under continuous edits and all five product obligations open.
