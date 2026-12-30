# Catching up between devices

## What you see

You change the title of a note on your phone while your laptop is
offline. On the laptop you add a paragraph to the same note on the
same branch. When the devices meet, either directly or through your
server, each finds what the other lacks. Once both edits are accepted,
both devices show the new title and the paragraph. Each keeps the
original author. A proposal on another branch stays a proposal.
While connected, the devices keep sharing new changes.

They compare short descriptions of the history and ask about individual
changes. They send original signed changes, including changes to folders
and permissions, across all branches. Earlier versions can contain
text you have since deleted. Local typing drafts and the answers the
host saved for your commands stay on your device.

If the link breaks, progress already saved survives an ordinary
disconnect. The devices compare again when they meet. They may repeat
questions or send a copy twice. They check what each actually kept
before claiming a transfer is complete. A device can save a change
that depends on an earlier one and wait to show it. It skips versions
it cannot read and looks again after an upgrade. You see when a
transfer is queued, a change is waiting or a version was skipped.
When space for waiting changes runs out, the receiver still takes
repairs. New edits can still arrive while earlier changes wait.
The sender keeps deferred changes for the next comparison.

## One person with four devices

The server keeps all four connected. Small transfers go
straight through. For larger transfers two devices can upload at a
time. Other senders see that they are waiting and take turns after
each page. The estimated sync buffers for four devices take fourteen
and a quarter mebibytes while caught up, eighteen and a quarter with
both places in use. Network and security costs come on top. Temporary
files and permanent history also need disk space.

The full server still has to prove it fits its memory budget and
answers typing promptly. There is no deadline for catching up. A
missing change, short contacts or too little space can prevent it.
A transfer confirmation is no promise of a backup. Recovery can lose
a confirmed change.

## Decided

The owner signed this file and [Who may sync](5-sync-authority.md) as a
whole (D153), with this answer and the four given there.

| Question | Answer | Cost and alternative |
|---|---|---|
| How many devices can be at work at once, and what happens to the next one? | Six. For a seventh, the longest idle connection comes to rest: it stays connected and gives its place. If all six are working, the newcomer sees Busy and retries later. | A device at rest may wait for a place when something happens. The number at rest is bounded too, and the oldest of them has to compare again. Seven would fit the same buffer allowance with only one large receiving place, so a single stalled upload could block all other large transfers, and a large exchange of grants would need 2 MiB of its own. |

### Settled without a question

- A large exchange of grants and revocations borrows both receive
  places for at most 30 s and the batch begun by then (§7, D154). This
  came after the reviews and is in no model. The owner signed it knowing
  that. It is checked with the code.
- Use one duplex connection. A long catch-up can run alongside edits
  going the other way.
- In the ordinary writer slice, report no room only for excess pending growth.
  Keep taking repairs. A later comparison may repeat work.
- Read the committed cut on another thread through bounded ledger
  reads (§5). Wide histories may still require full scans.
- Divide temporary disk space equally among follower slots. A large
  comparison may have to stop even while another share is unused.

## Status and evidence

Sections 1–6 run in process in `deve-core::sync` over `deve-ledger` committed reads.

**Signed by D153.** The code may start on a branch of its own (D149).
Keep the signed rules, gates, formats and interfaces of the other phases
unchanged. Acceptance follows Phases 2, 3 and 4.
The [model](../../experiments/sync-model/README.md) gives the commands
for all experimental counts. Resource sizes and deadlines proposed for
trials are estimates. Format widths, decision references and acceptance
thresholds are inputs from the cited specifications. Proofs remain
**candidates**. The earlier review of §§2–4 does not cover this revision.

**Settled by D142.** Compare heads by group on reconnect. Keep no peer
cursor. Use Bloom only as a hint and repair in order. Name at most 256
recorded, unadmitted IDs only to an authenticated peer of the same
repository. Use existing membership probes and bounded scratch. A
derived index needs measured scan costs first. The gap question stays
in the B5 fixture. A5 is unchanged.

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
Check the end of §§2–5 for this cut before scanning from that position.
Only Done certifies the recorded prefix (§7). A concurrent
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
2. Fix the current tip as the scan limit. Validate each successive row
   as in step 1. In admission order, restrict to V and take the longest
   contiguous prefix of whole rows fitting one page by both slots and
   offered bytes. If the first row alone exceeds either limit, page it
   alone. Include filtered-empty rows, even in a zero-page plan. Name
   the last included position with its full fingerprint. Use exact
   offers (§5), even for echoes. A peer that supplied an original
   already has its record and requests no body.
3. Check the end of the entire plan (§7). Induct over its rows, then
   over admissions within each row. Every supported predecessor occurs
   in the cut, a previous plan, an earlier row of this plan or earlier
   in the same row. Thus, starting with a covered prefix, recording
   every offered slot extends coverage through the named position.
   Never infer coverage from the position alone. The prefix belongs
   to this source alone. A receiver cannot recompute it from filtered
   replies, and peers never compare their commit numbers.

An abbreviated row advances the eviction boundary even if its header
survives. A position before it, a missing suffix, prefix mismatch, position
ahead of tip or new generation requires a fresh cut. Never invent an empty
row. A store error stops the attempt. A slow catch-up cannot pin the cache.
After either recovery, a lost cut, uncertain commit, disconnect or change
of support, retire the session and reconnect from the actual ledgers.
A connection that wakes from rest (§7) starts at step 1 with the position
that the peer confirmed before. The same checks hold for it.
Ordinary open may retain delivery rows. Rebuild starts a new generation.
Recovery may lose a confirmed commit (D119), or a restore may reuse its
number. Keep **no persistent peer cursor**. After upgrade rediscover with
**every** peer even if the heads appear unchanged.

[`Reader::delivery_commit`](../../crates/deve-ledger/src/store/commits/delivery.rs)
checks the position and reads the next row and admission headers.
The caller binds the instance and still needs original frames. Neither
a Phase 2 branch cursor nor the discardable delivery cache supplies S.

## 2. Compare DAGs

For rules 2 apply the [directory rules](adoption-store.md#6-sync-covers-and-digests).
Use physical targets and full typed lines. Target 03 has its own cover. In the
directory combine it with 00 in group zero, preserving the existing Heads encoding.
For a v1-only history this reduces to the rules below.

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

**Counts.** A [chain](../../experiments/sync-model/probe.py) missing
only its supported, unrecorded tip takes one head, at most one probe
and one original. In the 20,000-edit typing model with 10,000 missing,
two writers seeing each other two edits late take **13 probe rounds,
28 probes and 16,131 candidates**. With five writers and delay five
the counts are **10, 86 and 13,091**.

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
2. Bind the authenticated pair and repository through §7's binding,
   both version sets, direction, cut or commit position, limits, page,
   mode, ordered IDs and fresh attempt. Verify sequence, lengths, order,
   completeness and end. Retire failed attempts. A late reply cannot
   satisfy a new request. A reply sent before a source restart can
   arrive before the receiver learns of the restart. On uncertainty
   retire the connection and use §1.
3. Pass originals only through the ledger, preserving author and first
   verified signature (G10). Advance the contiguous recorded prefix
   only after every slot is durably present. A copy refusal or an
   unrecorded failure cannot fill a slot. Recheck heads for admission
   separately. Report unresolved versions, holds or other admission
   gaps. A completed record transfer promises neither admission nor an
   archive receipt. A pass with a deferral (§7) is incomplete.

**Candidate proof.** C is already recorded. In each exact page the
records already present and the checked requested originals cover the
page. In each direct page all originals are checked. Induct on completed
pages with records persistent over the attempt. Thus at the checked end
`T ⊆ R_final`, even if every Bloom answer was wrong. The order argument
applies to all eligible predecessors still needed.

**Missing dependencies.** Drop the separate gap question from this
protocol. For any missing ID that a source could answer positively,
`x ∈ T \ R`, so `x ∉ C` and its DAG cannot be skipped. It is already
offered by this transfer. An unavailable or deferred ID stays open.
Keep the explicit question in the signed [B5 §F rules-version fixture](1b-b5.md) and the
baseline model (see the [fixture study](../research/2026-11-24-b5-fixture-model.md)).
Test `n2/n3`, isolated `n5` and the negative peer on
upgrade. A peer's answer cannot stand for all peers.

### Local work and memory

- Run capture on a bounded reader worker off the engine thread. Use
  one [Reader::at_cut](../../crates/deve-ledger/src/store/reader.rs)
  snapshot for the target covers and delivery position. Return store
  errors through the closure so the store can stop. Budget the full
  scan and pinned pages even on a worker.
  At the receiver freeze A likewise and take the IDs in `pending_frames`
  up to the summary limit plus one (overflow forces exact mode).
  Later short reads test membership against the frozen covers even
  after appends. Use current records to avoid redundant requests.
  Release every read transaction before waiting on a peer or credit.
  The proposed bounded ledger reads need all raw `heads` rows across
  branches, repository history, position, ordered admissions, frozen
  membership, current record states, original signed frames by ID and
  the bounded pending ID list. Keep storage types inside the ledger.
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

## 7. One disposable session

This specializes §5. All peer limits, timers, admission and
scheduling choices below are provisional, even where borrowed unchanged.
Use the ordered duplex connection supplied by authority. A lane is one source
and its receiver, named by the source's connection end (dialler or acceptor).
Each end captures S and the reverse lane's A together. No second comparison.

### Wire and authority boundary

Use [P6](2-p6-wire.md) WebSocket framing, one JSON-RPC push per text
message both ways, its strict scalar types, hex IDs and canonical base64.
Select `deve.sync.v1` at upgrade. P6's `deve.v1` fixes the roles, call
catalogue, local binding and branch views. Keep that endpoint unchanged.
The host can supply framing to sync without a ledger dependency in protocol.
Use [transport::config](../../crates/deve-protocol/src/transport.rs) unchanged.
The upgrade has a fixed name and local URI today and needs parameters.

[Who may sync](5-sync-authority.md) owns admission, including when
places are assigned after proof, replacement and simultaneous dials.
Enter Open only on its approval. This section consumes a fresh binding
(encoded as a P6 Digest),
a yes or no for each use, and notice of change. Check the binding at
Hello and capture, on input, on every output including hints, credit
and replies, and at engine dispatch after any queue. The last check
and handoff must be atomic with respect to withdrawal. A no, an
unavailable answer or a change retires both lanes, even at idle or
mid-part. Drop queued work and unsent bytes. A slice or bytes already
handed off may finish. Send nothing further under the old binding.

For this peer profile estimate B = 64 KiB per raw part and M = 128 KiB
per encoded message. Keep W = 2 MiB per page and per data window,
b = 256 frames. These are **sync** parameters. They change no P6 limit.
Require profile equality. Use compact ASCII, literal keys, no escapes,
extras or duplicates. Allow at most 4 KiB for envelope and metadata
outside arrays and blobs, including delimiters. A full part needs
87,384 base64 bytes. The largest budgeted message is the hint at
108,632 bytes including a full bitmap, 256 quoted hex IDs with commas
and envelope. A directory vector, the version set and b ID/length pairs
each fit separately. A [v1 frame](1b-b5.md) fits W at
`4 + 2²⁰ + 64` bytes. [The sizing calculation](../../experiments/sync-model/turns.py)
assumes compact headers, including minimal decimal counts.

All data carry binding, lane and consecutive per-sender per-lane number m
from one. Replies cite the triggering m. Use P6 u64 counts and offsets,
indices from zero, u32 frame lengths. Abort on overflow. Masks use one bit
per item in order, low bit first, zero padding. Versions index all u16s
(8 KiB, bit zero clear). Position is 16 generation bytes, number and Digest.
Use Bytes for binary fields including S1's 33-byte target. The connection
binds both Hellos, both cuts and the current plan without repeating them.

### Transitions

Only the following messages in order, plus controls at any time. Arrows
point from source to receiver (→) and back (←). Await each indicated reply.
Wrong state, binding, number, reference, size, order or end aborts both.
No in-session retries. Zero counts close empty sequences explicitly.

1. **Open.** Each sends → `Hello(repo, versions, M, B, W, b)` first.
   Check both. Subscribe to the local tip watch, then capture §1 and §5
   together and release the read. Each sends → `Cut(position,H,digests?)`.
   Wait for both. H is total heads, so H = 0 supplies the empty bit.
2. **Compare.** For H > 256 require §2's 256 Digests in group order
   (tag `deve.sync.heads\0`, big-endian count) and ← `Diff(mask)` of
   unequal groups. Otherwise omit both and list all.
   → `Dir(targets,heads)` counts the transmitted subset, then for each
   nonempty target in S1 byte order → `Heads(target,total,offset,ids)`
   in consecutive pages of 1..b strictly increasing IDs, each answered
   ← `Have(mask)` against frozen A. Check totals including inferred heads
   against H and recompute advertised digests. Retain source heads for
   the final admission check. Both derive the same initial K.
3. **Search.** Zero or more §3 rounds, each → `Probe(round,total,offset,ids)`
   paged as above with fresh IDs, each ← `Have(mask)`. Add positives to K.
   → `Boundary(rounds,probes)` checks both counts even at zero. Drop search
   queues. ← `Hint(exact | bloom(salt,count,bitmap,exceptions))` uses §4's
   model sizes, exact also when no work. Take the first seven big-endian
   u32 words of SHA-256(salt ‖ raw ID) modulo bit count on nonempty maps.
   Exceptions are sorted E or overflow. Drop receiver K after Hint and
   source K, marks and Hint after freezing the ordered plan.
4. **Transfer.** → `Plan(position,pages,slots,bytes,skippedVersions)` for the cut,
   thereafter through §1's last included row (same generation, strictly
   increasing number).
   Report the mask of filtered rules even if none are common.
   Count all offered frame lengths before Want, including echoes.
   Check the running sum against bytes before staging and equality at End.
   * Zero pages go straight to End. Otherwise, up to and including
     64 KiB in the **whole plan**, send Page
     immediately after Plan, then after each page reply while pages
     remain. Use the follower's private buffer. No Queued or Ready.
   * Above that threshold the receiver requests a local place for
     exactly the next page. If it waits, send ← `Queued(index)` once.
     Send ← `Ready(index)` on allocation, immediately if possible. Both
     cite Plan and use normal reply credit. Each Ready permits one Page.
     The first grant costs a round trip. A later
     one can follow the previous page's reply in the same flush.
   * In either case send → `Page(index,mode,[(OpId,length,received?)])` with 1..b
     slots, IDs unique within the plan, lengths ≥ 4+2+64 and sum ≤ W
     even if all wanted. Abort Limit on an unrepresentable original.
     `received` is the u64 of the sender's own record ([S1 §3](2-s1.md)),
     left out where that has none (D154). The receiver writes it, or its
     absence, into the record that it makes for this op, in place of its
     own clock. A record that exists keeps its time. Accept every value.
     No digest covers it, and no judgment, order or limit reads it.
   * Exact gets ← `Want(mask)` for absences from **current** R. Direct
     selects all without Want. No ID outside this page can be requested.
   * Concatenate selected B5 frames in slot order. For z selected bytes
     send → `Part(page,index,bytes)`, exactly ceil(z/B) ≤ W/B = 32 parts,
     full except possibly the last. Zero means none. Reserve first. Check
     lengths, part order and ledger-computed IDs against selected slots
     before dispatch. Apply the staged page in slices below.
   * ← `Recorded(page)` citing Page only after every slot is durable, also
     on empty Want. If a slot could not be stored under
     [the pending rule](#a-full-pool-must-still-accept-repairs), send
     ← `Deferred(page,mask)` instead. Set bits only for withheld selected
     slots and at least one. Require every other slot durable. This
     reply advances the page scan only. Remember any deferral through
     End even if a later page succeeds. Release page storage in either
     case. For larger plans await Ready before each further page.
5. **Finish.** → `End(pages,slots)` must match Plan and actual counts,
   including zeros. Recheck source heads locally for the cut. Release
   the plan and, after the last lane using it, comparison scratch.
   * If all plans on this lane through this End have no deferrals,
     return ← `Done(position,states,headGap?)` citing End. Only a
     matching Done advances the contiguous recorded prefix.
   * Otherwise return ← `Incomplete(position)` citing End, including
     after later clean plans. Remember one bit per lane until a new
     comparison. Keep the last covered position, if any. Report the
     pending limit. A Recorded for a later page cannot fill the gap.
   * Both replies move the **scan** through the named position. Follow
     from there even after an incomplete initial cut. Leave the other
     lane running, including any queue ticket, grant or unfinished cut.
     Do not retain a list of holes. Schedule a fresh comparison on a
     later connection with capped backoff, even if no more edits arrive.
     Keep following meanwhile. For a planned retry let both current
     units finish, including queued pages, before closing. Keep backoff
     across repeated gaps. A support change still requires §1 recovery.
6. **Follow.** Read §1's next batch of rows and go straight to Transfer,
   exact only. At tip, wait on the already registered watch, rechecking
   the latest value before sleeping. Coalesce wakes. Wake on
   teardown too. Keep no snapshot or per-peer backlog. Any §1 invalidation
   ends the session. A later connection starts at Open from both ledgers.
   With nothing left on either lane and no gap the connection comes to
   rest, and goes on here when it wakes (§7).

### What survives

Use [B5 §A.7](1b-b5.md) and [S1 §§2, 5–6](2-s1.md) delivery only.
No settlement, journal, waiting claims or `rejected_seen` (D51). Return a
mask of states seen at page checks (admitted, parked, held, rejected) and,
for the cut only, a boolean for any source head unadmitted at its check.
Report these possibly stale observations locally with skipped versions.
Forget remote reports after this unit. Only §4's E volunteers pending IDs.

- Keep the first verified signature. Offer only admissions. A recorded
  rejection (stages 7–11) is terminal. Never request any recorded body
  again while it remains, whatever its state.
- Parked and held fill slots too. Restore recorded states on open. Re-run
  from stage 7 on dependency changes, also held ops on a limit raise.
  Seek missing dependencies in each peer's ordinary plans and later
  admissions. D50 checks only admitted revocations before local signing,
  including while a root-signed revocation waits for dependencies.
- Unknown versions are filtered only after discovery. If delivered they
  are copy-refused, never kept or forwarded. Any copy refusal or unrecorded
  rejection (stages 2–4) aborts the page and session even on a duplicate.
  Retry missing IDs with another peer or on fresh comparison after repair.
  On support change reconnect to **all** peers, even with unchanged heads.

**Candidate proof.** Under the cut assumptions and sound scratch, in
every interleaving each lane's matched Done implies §5's record cover.
Concurrent writes can only grow R. Each first admission is in the cut
or one later numbered commit. By §1 induction no Done skips a row, even
an all-filtered one. After a hole the scan can pass it but that lane
cannot issue Done again on this connection. A commit between finding
tip and sleeping changes
the watched value and stays observable. Registering afterwards could
miss the last wake forever. Progress needs fair service, sufficient
resources, timely delivery and a suffix retained until read.

### Credit, writer turns and cancellation

Use [S2 §5.4](2-s2.md)'s byte rule per sender per lane. Before sending
require `in_flight + encoded_bytes ≤ W`, including replies, envelopes
and parts. Keep at most 64 sizes (P6 part count), waiting also at that
count. On validation and bounded staging send `Credit(lane,through)`
cumulatively by m even mid-page, independent of writer progress.
Free only the sender's actual sent sizes once, ignore old credit, abort
if ahead. Waiting for Recorded instead can deadlock on W raw bytes
expanded by base64.

Reuse P6's part arithmetic, Bytes codec, assembly clock, charge through
last owner and consecutive staging checks. Extract byte accounting from
`server/streams`. Its branch cursors and `client/stage` install whole views.
[UploadPlan](../../crates/deve-protocol/src/parts.rs) and `Assembler` bind
writes or Frontiers. Peers commit prefixes of originals. Repeated parts abort.

Keep reading while writing or waiting. Reserve one coalesced Credit per
lane and one terminal `Stop()` or `Abort(code)` per end outside data credit,
each bound to the connection and ≤ 4 KiB. Prioritize terminal then credit.
Rotate ready lanes by message. Stop is voluntary. Abort reports Protocol,
Limit, Copy, Busy, Timeout, Reset, Authority or Store. Send a terminal
at most once if allowed. Never wait for an answer.

Give all sync **one** place in [P6's engine rotation](2-p6.md).
Rotate ready peers there, then ready lanes. A visit does one bounded read job
or one writer slice. Queue only the next job. Dispatch §5 capture
separately, including the repository scan. Never wait on the engine
thread for that worker. Release reads and hot state before network or
credit waits. Yield scratch walks between pages. No competing writer.

- **Proposed rotation.** Observe arrivals and cancellations during the
  visit before returning the sync place to the tail. All runnable locals
  at that check go ahead of it, including a newly registered connection.
  Preserve local order. This ordering must be tested in the
  [host](../../apps/deve/src/host/engine.rs) when adding sync.
- **Candidate count bound.** A local edit is runnable when the engine
  has its job at the front of its connection with reply space. If it
  stays runnable, at most one sync visit, including one in progress,
  can precede it. Once served, the single sync place rejoins behind
  that edit. Hence at most **one peer write transaction** can precede
  it. With q earlier jobs on that connection and continuous readiness,
  apply the argument to each front in turn to get at most q+1. Time
  before readiness and work on other local connections are extra.
- **No time bound.** Use one
  [product slice](../../crates/deve-core/src/engine.rs) per write visit
  at most. Advance by consumed only. Trial estimates use the
  [default limits](../../crates/deve-ledger/src/store/mod.rs) of
  256 frames and 4 MiB (here at most W), with a soft 4 ms check
  [between frames](../../crates/deve-ledger/src/store/engine.rs).
  Even the first frame runs its entire fixpoint. There is no interruption
  of a frame, its wake-ups, the Immediate commit, view updates or
  publication. All can keep the next edit waiting past that check.
- **D137 (3) remains open.** R3 missed its gate. The actual server must
  meet the [Phase 5 gate](../roadmap.md) from planned keystroke to
  answer during large imports, or the owner must revise it, before
  Phase 5 puts a server into use. Record A6 separately under continuous
  edits with peers catching up, including cold start, long opens, both
  latency percentiles and peak memory. This model times nothing.
- On stop, abort, timeout or loss cancel both lanes, discard partial parts,
  queued slices, replies, credit, watches and positions. A dispatched
  transaction may commit, including later good frames beside a bad copy.
  Committed prefixes stand. A store failure triggers P6 fatal stop.
  No further publication or completion. Resolve unknown outcomes only
  from recovered ledgers (D119, D138).

### Followers and receive places

**Estimates for a trial.** Charge every connection its high-water codec
cost even at the tip. U = 64 KiB. Use P6's
[buffer arithmetic](../../crates/deve-protocol/src/limits.rs) with M
above, on the same I/O thread and within the once-only growth and decode
reservation. Keep one bounded parse, one encoded output, one outgoing
part and a fixed allowance per lane for descriptors, hints, controls,
timers and bookkeeping. Count spare capacity. Spill larger sets.

~~~text
codec = (4M + 1 MiB) + 2(M + U) = 1,920 KiB
follower = codec + U upgrade + M parse + M output + B part + 2M metadata
         + 64 KiB small plan = 2.5625 MiB
G(p, a) = 4 MiB shared engine scratch (assumed) + p × follower + a × W
~~~

Within the provisional 24 MiB **buffer** allowance reserve six
followers and two shared incoming pages. The 4 MiB scratch assumption
needs measurement, including capture and writer overlap.
[The model](../../experiments/sync-model/probe.py) gives 14.25 MiB for
four followers without shared pages, 18.25 MiB with both places in use,
23.375 MiB at six with both places (including 384 KiB for small plans),
25.9375 MiB at seven. Reserve for both
places even if free. Retain the follower charge until the last
owner releases it, including jobs left after disconnect. A failed
second endpoint releases the first. Release by attempt, so a delayed
close cannot cancel its successor.
At capacity ask the longest idle connection to come to rest and hand
its place to the newcomer. Idle starts when both lanes wait at the tip
with no queued work, outstanding credit, grant, gap or pending wake.
Polling does not reset idle time. If all six are working there is no
spare place. The newcomer sees Busy and backs off before asking again.
There is no fairness promise for an excluded connection.

A connection that has been idle for 10 s (provisional), or is asked to,
comes **to rest** ([ADR 0029](../adr/0029-one-process-per-device.md) §3).
This end does it alone. It sends nothing, and the other end does not
notice. The place, the reader, the scratch and the buffers go back, and
with the last user the store closes. The position that the peer has
confirmed stays, with its rules, the binding, the counters of both
lanes, the end of its right and a message that has come in part. Pings,
answers and the 30 s clock of silence go on.

It wakes when the peer speaks, or when its store says something else than
was noted: another position, compared as a whole and not by its number,
or another end of the peer's right. The process looks when it takes the
connection, after each commit or change of the rights, after each opening
and before each closing. A wake holds the store open. It waits for a
place in a line that no newcomer passes, has the right judged anew,
validates its position (§1) and goes on with both lanes. Without a right
the connection ends and nothing more is said. It also ends if its store
fails, or if a wake takes longer than the clocks of the other end.

For each 512 MB of the allowance 128 connections can rest, 32 at least
and 1,024 at most (provisional). The oldest makes room and sees Busy.
A silent one keeps about 32 KiB, one that has begun to speak a message
more: 4 MiB for 128, and 20 MiB at the worst. [Inferred] from the
buffers of the codec, outside the allowance above.

Each **receiving process** runs one FIFO across its repositories for plans above 64 KiB. Give each
connection attempt at most one ticket, held or waiting. At the tip,
during comparison and between units it has none. Release the page
after its last owner, including the writer, before waiting for further
network progress. Grant a free place to the oldest waiter. Rejoin at
the tail even with a long plan. Remove a cancelled waiter immediately.
A new attempt inherits no place. A connection with work in both
directions can hold a place at each receiver. Sending streams from
the frozen plan one part at a time without acquiring a local receive
place. Serve output and credit even when waiting for a reverse grant.

Before Open, step 3 of [Who may sync](5-sync-authority.md) can need up
to 4 MiB for grants and revocations. Above 64 KiB it takes one ticket
at the tail of the same FIFO. At its turn it waits for both places together.
Each op is checked as it comes, so only what the root signed can hold
them. Large transfers wait meanwhile, for at most 30 s (provisional) and
the batch that the writer has begun by then. That one is finished and
stays, and no further one begins (D154). The allowance stays as it is.
Neither the model nor a review covers this paragraph.

**Candidate fairness argument.** Leave out such an exchange,
which comes at most once per connection. Once queued, at most three other
waiters are ahead. New arrivals and returning holders cannot pass.
Every release serves the front or finds it gone. Thus the fourth
release at latest serves a continuing waiter. This assumes a live
link, fair engine and I/O polling, finite jobs and eventual completion
or cancellation of granted pages. A stopped writer gives no elapsed
time guarantee.

**Whole server still open.** [P6 part 9 §4](2-p6-9.md)'s local
reservations alone are estimated at `9,437,184 + 12 × 25,798,397`
bytes. With redb, assemblies, replicas and views their worst-case sum
already exceeds the host limit. Keep D104 and D137. Require a joint
run with peers under D104's CPU and memory limits without swap.
Enforce run A's high-water gate through final reads before serving.
G excludes the following costs. Estimate them separately and measure
them together under the container limit.

- Charge kernel socket buffers to the container. A trial allowance
  of 2 MiB per lane would add 24 MiB at six duplex connections.
  Verify actual socket accounting, including connections in proof.
- Allow one original at the sender per active upload, up to
  1,048,644 bytes each in v1, in addition to the streaming part.
- Count the four provisional proof places of [Who may sync](5-sync-authority.md), including
  upgrade, proof messages and verification scratch. Count TLS handshake
  and live record buffers for every protected connection. These sizes
  depend on the transport and remain unmeasured.
- Include allocator overhead, caches, fixpoints, views and D119 checks.
  Measure RSS and container usage separately. Reduce budgets on a miss.

### Temporary space and deadlines

- Divide a separate temporary disk quota Z equally between **follower**
  slots. Keep §5 sets, plans, runs and merge passes within Z/6 per
  follower, including indexes and simultaneous copies. Charge before
  growth through deletion. Sweep abandoned files under exclusive
  ownership before accepting connections. Abort Limit on exhaustion.
  No transfer total cap. Measure reads, pinned pages and spill traffic.
- For trials estimate the D137 clocks (handshake 5 s, Hello 10 s,
  message read/write 30 s, drain 5 s), 30 s per required
  message or blocked credit and 60 s for assembly from Direct or sending
  Want. Drips never extend these. While Queued, display **waiting for
  a transfer place** and suspend only the wait for Ready. Keep normal
  transport liveness checks and cancellation. After sending Ready,
  require Page on the ordinary deadline. Recorded or Deferred is
  due only after the writer finishes the page. The sender cannot see
  writer scheduling, so apply no required-reply clock while waiting
  for that result. Keep credit, transport liveness, cancellation and
  deadlines on actual writes. Back off after Busy.
  A fresh comparison can repeat full scans.

### Load interface

Before a server takes another peer's history, require the engine's
go-ahead for the proposed delivery, including the resulting cold loads
and wake-ups. Obtain it before any irreversible effect. If unavailable,
abort with Limit. Keep earlier commits, acknowledge no unrecorded slot
and advance no position for the interrupted unit. D114 (3) owns how the
engine can give that answer.

### A full pool must still accept repairs

Estimate an ordinary repository limit of 1,024 records and 32 MiB of
original frame bytes in `pending_frames`. Count **all** rows, including
held and terminal rejections. Recount on open, update from committed
deltas on every path, and preserve pre-existing excess. The rules in S1
§§2, 5–6 require the original, its first verified signature and its state
to survive. Do not evict it, expire it or roll back a delivery.

Use the ordinary bounded writer slice. Inside its one transaction,
judge each frame against the effects of earlier frames and their
wake-ups, including space they freed. Charge every consumed frame
against the slice limits. Keep the usual copy checks, Stop and Guard.

1. Admit a usable original directly to `dag_log` even at either cap.
   This includes an ancestor absent from `waiting`. Its fixpoint can
   only reduce pending occupancy. A duplicate adds nothing. Copy
   refusals and early rejections take their usual failure path.
2. Only a new original that would stay unadmitted needs room. If it
   fits both quotas, keep it as usual. Otherwise report **no room**
   for that slot and write nothing for it. Count it as never arrived.
   Continue within the same slice and through later pages. Report the
   holes after commit. Their source keeps the originals for reoffer.
   No finite pool can keep every unresolved body of an arbitrarily
   long chain on its first arrival in reverse order.

This is a proposed slice report, outside B5 outcomes. No separate
ledger operation, transaction per frame or change to S1. Verify in
[the writer](../../crates/deve-ledger/src/store/engine.rs) that a
deferred frame leaves no change flag, row, dependency, publication or
replica edit. In particular `judge` currently marks a document held
on capacity failure. Install neither the disk nor in-memory hold for
a deferral, and preserve any prior hold. Test after restart as well.
A refused tree operation can discard the resident tree. Measure the
reload on the next use, including repeated refusals.

**Candidate progress argument.** Fix a finite dependency-closed set of
valid originals within support and replica limits. Assume a settled
fixpoint, no losses, adequate resources and repeated fair offers of every
missing original. Consider any complete pass in any order. A minimal
member outside A at the start has all dependencies admitted. It cannot
already be recorded, since the fixpoint would admit it. It therefore
admits on its turn or has admitted earlier. This holds simultaneously
for all such minima even with unrelated permanent rejections filling
the pool. Hence a nonempty difference shrinks per pass and clears in
at most the initial number missing. In §5 order each predecessor is
already admitted on arrival, so one pass suffices under those assumptions.
Version holes, holds, unavailable history and interrupted passes are
outside this argument. An incomplete attempt makes no cover claim.

## Future acceptance

Run the [model checks](../../experiments/sync-model/README.md) now.
Register these rows with real surfaces under D61 and D86
when implementing the [Phase 5 gates](../roadmap.md).

| Row | Required evidence |
|---|---|
| `sync_resume` | One real source above both 16,384 ops and 16 MiB. Interrupt pages and answers, kill and reopen, check persisted originals and missing hashes. Include live eviction, rollback and a commit larger than credit. |
| `sync_hint` | Force §4's minimal false positive and an all-positive page. Check exact repair, causal order, a fresh salt and bounded fallback. |
| `sync_upgrade` | Reopen parked gaps, contact every peer and exercise all three B5 cases in §5. |
| `sync_agreement` | Static LAN and relay-only deployments, competing and reordered copies. Compare admissions, L heads and authors. |
| `sync_adoption` | Partial adoption and cross-device undo over real sync. Compare text, author and approver at each step. |

For `sync_resume`, also require these real cases.

- Connect six followers, keep two busy, stall or drop a holder and a
  waiter. Try a seventh with everyone busy, then with several idle.
  Check Busy, the longest idle one coming to rest, retry, page handoff, bounded
  use under full duplex, the reverse lane and local edits becoming
  runnable during a writer visit. Withdraw permission at idle, after
  queueing and during a transaction. Check disk and publications.
- Hold a staged page behind other writer jobs longer than the message
  deadline. Require the link to survive and Recorded to follow commit.
  Withhold an actual required Page as a timeout control. Stall both
  large receiving places and check small plans at the threshold and
  one byte over, including a false byte declaration.
- Append during worker capture. Include unaliased branches, repository
  history, a pending list just over the limit and an original signature.
  Check frozen membership, error propagation and engine progress while
  the worker is paused. As a control, read the position after the append
  with the old heads and detect the skipped admission.
- Saturate each pending limit. Keep held and rejected originals, deliver
  an unnamed ancestor and a parent, and defer only excess growth on a
  mixed page. Keep following across a version gap, with the reverse
  lane queued. Check later pages, both ends after a kill, zero durable
  effects of deferral, no false completion and progress on reoffer.

These checks leave deployment, authentication, G4 export, remote mode,
A6 under continuous edits and all five product obligations open.
