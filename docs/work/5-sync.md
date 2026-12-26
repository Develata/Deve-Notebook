# Phase 5 draft · Catch-up between two peers

**Unsigned proposal under D112.** Follow admissions while connected.
On reconnect, compare heads once, find a common past and reconcile the
remainder. A single chain missing only its supported, unrecorded tip
takes one head, at most one probe and one original. In the 20,000-edit
model with 10,000 missing, two writers seeing each other two edits
late take **13 probe rounds, 28 probes and 16,131 candidates**.
With five writers and delay five the counts are **10, 86 and 13,091**.

The [model](../../experiments/sync-model/README.md) compares both exchanges.
Proofs are **candidates**. The other model family checked §2 to §4 by
hand and stressed the bounds of §3 on 60,000 small graphs, with no open
blocker (2026-12-26). Nothing is checked formally. D142 settles the
direction. Signed text, gates, interfaces and storage stay unchanged.
Product work waits for owner sign-off of the whole draft. Acceptance
follows Phases 2, 3 and 4.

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

[`Reader::delivery_commit`](../../crates/deve-ledger/src/store/commits/delivery.rs)
checks the position and reads the next row and admission headers.
The caller binds the instance and still needs original frames. Neither
a Phase 2 branch cursor nor the discardable delivery cache supplies S.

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

Both covers depend only on the admitted set. Each subtracts a fixed
union of named IDs. Admission order, aliases and signatures are immaterial.
Group documents by first DocId byte, tree and repository in group zero.
Compare 256 SHA-256 digests (8 KiB per vector). Hash a domain tag, group
byte and sorted nonempty entries of S1 target, u64 count and sorted raw
head IDs, including opaque versions. Bind both cuts and check completeness.
Assume no collision on compared inputs. Equal groups then give both peers
the same heads locally. Without this assumption use full lists. The model
also sends lists directly for at most 256 source heads.

On differing groups send the full source directory for those groups.
Count targets and strictly ordered ID pages, with checked ends even at
zero. Compare each ID against A. Only a target with an unadmitted source
head proceeds. Extra receiver edits can cost a group without requiring
data. The reverse direction checks its own cut.

**Candidate proof.** From every x in a finite slice, moving to strictly
larger elements of that slice terminates at a maximal one. Hence
`S_g ⊆ ↓H_g ⊆ S`, and `↓(⋃ H_g) = S`, also for empty S. If
`H_g ⊆ A`, closure gives `S_g ⊆ A`. The converse follows from
`H_g ⊆ S_g`. Neither R nor a version-filtered set of heads suffices.

## 3. Find K without a stored cursor

Mark all source heads seen. Start K with every source head in A,
including equal groups. An empty-A bit allows D = S without probes.
Otherwise start with the negative heads as work. Probe only A.
A negative proves **every successor** missing by closure. A positive
adds just itself to K. Never infer admission above it.

Use one FIFO queue across forks and targets. Expand a vertex by appending
its fresh direct dependencies in stored order (parents then auth).
Ignore skipped targets and mark each ID seen on enqueue. For X the
expanded vertices and M those of X proved missing, enforce two
**cumulative** limits, writing e(x) for the number of dependencies.

~~~text
|X| ≤ 2|M| − 1
probes so far + number of queued and reserved IDs ≤ Σ_{x ∈ M} e(x)
~~~

1. Expand all work in ID order, adding it to both X and M. This always
   fits, even initially. Each negative pays for itself and at least as
   many probes as it queues.
2. While room and queue remain, take the front ID. Reserve it for
   probing if it is a root or replacing it by fresh dependencies would
   exceed the probe limit. Otherwise expand it into X alone.
3. Probe the reserved IDs and remaining queue in one round of counted
   pages. If none, stop. Add to M those vertices expanded in step 2
   this round that reach a negative probe through such vertices. Follow
   **all** such paths, including joins. The negative probes become the
   next work. Stop when work is empty.

Put `C = ↓K`, `D = S \ C`. Each peer tests C locally. Only `D ∩ T`
enters data pages. Receiver heads alone can miss a shared base after
two sibling edits. Sampling one total order can miss a parallel arm.

**Candidate bounds.** For d = 0 there is no search or residual. For
d > 0 let H count all source heads, h the negative ones, N = |S|, P
the probe IDs and r the nonempty adaptive rounds after comparing heads.

~~~text
d ≤ |D| ≤ min(N, 2d − 1)       r ≤ min(P, d − h + 1)
P ≤ min(N − H, Σ_{x ∈ S \ A} e(x))
~~~

Closure gives `C ⊆ S ∩ A`, hence `S \ A ⊆ D`. If A is empty this
settles the bounds. Otherwise every head ends in C or X. Every dependency
of an expanded vertex ends there too, since skipped targets lie in C.
Thus `D ⊆ X`. Both limits hold by construction and `M ⊆ S \ A`.
Probes are distinct nonheads. Each further round needs a fresh negative
probe. With b IDs per page even serial replies cost at most `P/b + r`
pairs. H can equal N. Here d includes parked and opaque gaps.

**Growth.** After step 1 write `a = 2|M| − 1 − |X|`. If step 2 expands
s ≤ a more, step 3 proves q of them missing and f ≥ 1 probes are
negative, next round has `a′ = a − s + 2q + f`. If `q ≥ 3a/4` in each
continuing round then `a′ + 2 ≥ 1.5(a + 2)`. Since a starts at h − 1
and never exceeds d − 1, `r ≤ 1 + log_{3/2}((d+1)/(h+1))`. All 13
[typing cases](../../experiments/sync-model/test_search.py) satisfy
the hypothesis. It need not hold on arbitrary DAGs.

- On a unary chain with one head, probes at distances 1, 3, 7, … clip at
  the root. A negative doubles |M| until clipping. At most
  `ceil(log₂(d+1))` rounds and probes, attained with `|D| = 2d − 1`
  for d a power of two and N ≥ 2d. Ordinary single-parent edits have
  one dependency when the parent already covers all witnesses, since
  [S2 §2.6](2-s2.md) minimizes `auth_deps`.
- Take layers of width w ≥ 2 with **every** nonroot naming the entire
  preceding layer. For integer j ≥ 1 and `d = w(2^j − 1)` missing from
  the top and N ≥ 2d + w, r = j, P = (w+1)j and |D| = 2d − 1.
  Indeed each round starts at |X| = |M| = m, a multiple of w starting
  at w. Expand m − 1 more, leaving one sibling and a full older layer
  to probe (queue at most 2w − 1 ≤ w²). Until m = d all are negative,
  proving the whole expansion missing and giving next m = 2m + w.
  At m = d all are positive and cover none of X.
- Linear rounds remain possible. Each of d missing forks on a spine
  names the next vertex and a distinct admitted side vertex. The spine ends
  at an admitted vertex. Every admitted endpoint itself names two
  private roots. Each pair exhausts the probe allowance, so r = d,
  P = 2d and |D| = d. One missing merge over N − 1 admitted roots
  probes all N − 1, even at d = 1.

Copying stride d after d missing chain vertices (d a power of two)
onto d disjoint admitted arms of length d leaves d(d−1) extras in D.
Even a fresh |M| allowance per round alone permits quadratic waste.
At spine step i with i known missing, probe the next vertex
and jump two edges down each of `floor((i−1)/2)` disjoint admitted
arms. At most i fresh IDs, yet each arm leaves one extra in D. Here
unproved expansions stay charged. The source chooses the expansion
factor (recommend 2). A larger integer c in `c|M| − 1` grows a chain
by c per full negative round but permits up to cd − 1 candidates.

## 4. Bloom chooses how to send, never what to omit

The receiver summarizes exactly `R \ C` with a fresh random salt for
each exchange that needs data discovery. This includes recorded originals
outside S. Since `R \ C ⊆ (R \ S) ∪ D`, there are at most
`|R \ S| + |D|` IDs to summarize. The model uses
16 salt bytes, seven positions and `ceil(10m/8)` bitmap bytes for m
IDs. Empty means zero bitmap bytes and every lookup negative. Above
the bitmap budget (model default 64 KiB), stop collecting and select
**exact offers for all candidates**. Never send a truncated summary.
Bound its envelope separately. Salt reduces correlation across retries.
The proof uses no false-positive rate.

Also send a counted, complete list `E = R \ A` up to a separate cap
(model 256 IDs). On overflow send only an overflow flag for this list.
Include E in the bitmap either way. Neither hint adds to K.

In increasing L height, mark negatives. With a complete E propagate
marks to all successors in D, even through E and unsupported versions.
Send negatives directly. Send a positive directly only if marked and
outside E. With list overflow no positive goes direct. Then filter by V.
Keep **every** other eligible ID in its ordered exact slot, including
listed positives (empty request). All positives give an exact pass.
A stale negative can cost a duplicate.

- With a faithful filter a negative in D is outside R, hence outside
  A. Every successor is outside A, so outside R unless listed in E.
  This extends [Kleppmann and Howard §5.3](https://arxiv.org/pdf/2012.00472#page=9).
  A parked child of a missing parent shows why the exception matters.
  An unrelated rejection no longer disables propagation within the cap.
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
  The source search needs O(H + P + d) ID entries plus one decoded
  dependency list if §3 step 3 visits the round's expansions in increasing
  height, marking those with a negative or marked dependency. The model
  instead holds that round's reverse edges. Transfer marks need O(d)
  entries. The model's lazy closure oracle can also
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
at most `m − d ≤ floor((m−1)/2)` can precede the first missing one.
Even with arbitrary hints a connection reaching the first
`ceil(m/2)` slots suffices under the other hypotheses for d > 0.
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

## Owner decisions

**Settled by D142 (2026-12-26).** Compare on reconnect and keep no cursor
for a peer. Compare heads by group. Keep the Bloom summary as a hint, over
recorded originals, with exact repair in order. Name at most 256 recorded,
unadmitted IDs, only to an authenticated peer of the same repository. Use
existing membership probes and bounded scratch: a derived index needs
measured scan costs first. The gap question stays only in the B5 fixture,
and A5 is unchanged.

**Open, before product work:**

1. The read boundary with the ledger and host: the cut over all targets
   and the original frames. A branch subscription alone cannot supply it.
2. Framing, authority renewal, parking, fair scheduling, cancellation,
   resource budgets and the D114(3) loading bound, before serving other
   peers. Start with byte credit and disposable session state. Retain
   D50's admitted-revocation rule for local signing pending a separate
   decision on a root-signed revocation missing dependencies.
   Multi-repository serving and display time remain open.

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
