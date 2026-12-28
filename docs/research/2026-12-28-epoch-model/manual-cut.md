# Delete a document's old history by hand · D162

> Historical record. For current scope and status see [adr/0028-deleting-old-history.md](../../adr/0028-deleting-old-history.md).

1. Choose a version. See the nearest safe start at or before it, the estimated saving and what would disappear.
2. **Both shortcuts fail as stated.** A late undo can bring back a deleted letter. IDs alone cannot tell who may redo an undo.
3. Tell each continuing device once. It reports its work, including edits it has shown from others. Typing and ordinary deletes can continue.
4. Until the decision, wait on undo that touches the proposed start, edits on older copies and names for earlier versions.
5. An offline device delays deletion. The owner can explicitly leave it out. A returning user sees unsent work to review.
6. The reports can force an earlier start or no deletion. Show the result. Another round of replies is unnecessary for a permitted retreat.
7. If the issuer disappears, keep editing. The restrictions can last forever without a trustworthy decision or cancellation.
8. Keep who wrote each surviving letter, readable named versions and enough history to check later edits. A pinned version can consume all savings.
9. A size reminder deletes nothing. Optional half-deletion can find no safe midpoint. File shrink can require separate downtime.
10. This is a candidate for independent review. The [bounded checks](../../../experiments/epoch-model/RESULTS.md#smaller-manual-cut) give no release approval.

## Scope and definitions

Fix one repository, one MAIN document d and a finite acyclic set of admitted events with unique immutable body IDs, authenticated copies and total ID order.
For each event o, L(o) is its strict past via parents and authorization dependencies, R(o) via parents alone. Closure includes the seeds. Heads are maximal elements in the specified order.
A ledger version W is L-closed. T(W) consists of all d text events in W. A text version is an R-closed subset. A frontier denotes the closure of its heads.
Use [B5 §B](../../work/1b-b5.md) and [Undo §§1–5](../../work/1b-undo.md). Keep tree, grants, other documents and their histories intact. One document creation is implicit in the model.
The text primaries are Insert and Delete. Text controls are Undo and Revert. Tree moves and their controls use a separate replay DAG. The cut freezes only d.
For every control u, H(u) is the union of the text starts named by decisions in L(u). This is fixed on admission, monotone along dependencies.
Undo reaches exactly the primaries in R(u) with its target (author, intent) outside H(u). Revert reaches the union of its targets' reaches less H(u).
Require nonempty reach, and check type, DAG, past, author and inherited permission of **every** target, including frozen ones. A different author requires undo-any.
For each reached primary independently, a control is effective iff no effective Revert for that primary targets it. Any effective covering Undo disables that primary.

Let B be the previous start (initially ∅). For a requested text version X in T(W), seek the greatest C with B ⊊ C ⊆ X satisfying
* C is R-closed and ∀o ∈ T(W) ∖ C, C ⊆ R(o). This is [Eg-walker §3.5](https://arxiv.org/pdf/2409.14252#page=8) criticality in the replay order.
* ∀ controls u ∈ T(W) ∖ C, reach(u) ∩ C = ∅, even if cancelled. Refuse text proposals in W. Protect all pins or refuse.

Every such C precedes its complement in any one topological listing of T(W), so the candidates form a finite chain. An empty choice means no change.
For a → {x,y} → m → n, asking for {a,x} permits {a} in the union. Both heads together could qualify if authorized. No union of incomparable requests can authorize a larger deletion.

## One answer per participant

1. One non-rolling-back authority serializes decisions for d. At its own admitted version compute C₀ by the tests above.
   Bind repository, document, predecessor, unique attempt, C₀, roster, exclusions and permitted fallback. Cancel on a conflicting membership change. Serialize activation of new keys after resolution.
   Cover all signing generations and every service accepting, displaying or acknowledging protected work. Include host agents, remote clients and subscriptions.
   A [sync member](../../work/5-sync-authority.md) can be a read-only server. A proposal-only agent can have no sync grant. Count every relevant grant separately.
2. After admitting C₀, atomically record the promise and a closed report Wᵢ of everything accepted, shown, acknowledged or made, including forwarded work.
   Settle whole requests, outboxes, compositions and callbacks through that instant or postpone answering. Preserve every undecided original separately. Empty outbox after ACK proves no coverage.
   Promises apply to local signing, admission, wake-ups, display and remote settlement. Do not issue unsafe local controls. Keep an unsafe received copy waiting with its first valid signature.
3. Until resolution admit otherwise valid d text outside certified coverage only when C₀ ⊆ R(o), reach(o) misses C₀ for controls **at the old H(o)**, and the grant is outside the announced blocked set.
   Use a fresh base covering C₀ for typing. Recheck stale saves. Require new original anchors to cover C₀ in their named ledger closure. Keep causal aliases of registered originals.
   Preserve other DAGs' own checks. Both dependency kinds wait for held parents. Do not add pins requiring forgotten state. Keep the previous installed rule throughout.
4. With all reports and verified content take W = ⋃ᵢ Wᵢ. Include the predecessor. Check all C₀ is present. Take the greatest admissible C ⊆ C₀ in W.
   Require the blocked set to include every grant revoked in W. Represent explicit exclusions by revoking those grants. If necessary retire and retry, never infer a grant's end from a clock.
   Before release durably commit one signed M binding that scope, canonical L-heads of W, R-heads of C, complete start and protected names. A separate signed advance announcement adds no safety here.
5. W releases covered copies. After M retain W. Outside W require C ⊆ R for d text. For an unaware submission apply step 3 at C with the revocations in W.
   For one seeing M apply ordinary validity including H, grant and anchor checks. Thus C is a floor even for admitted unaware controls. Never silently reinterpret an old mixed undo with a new mask.
   An aware mixed undo reaches only the live part. A Revert only of frozen controls fails. A new original seeing M must name a version covering C. An alias must name the same original frontier and branch in its own past.
   Old off-base input can yield unverified recovery (Pending) even for a delete out of range. An otherwise eligible out-of-range delete still gets Range. A copy failure precedes deduplication. Descendants stay out through both edge kinds.
6. Before each switch check current issuance, complete W, local report coverage, all extra admissions, start, side data and reloaded tail. Switch atomically.
   Before each trim recheck roots, reader generation, pins, unreferenced storage and absence of any sibling decision. Stop on a fork. Never let a later winner erase evidence.

**What can be known.** No signed v1 body dates itself relative to a promise. The same bytes can be delayed from before or made after it. Even an admission report need not distinguish who made an event when.
If every possible origin participates, keeps a single durable promise and always signs new text over C₀ afterwards, missing C₀ implies creation before that origin's promise.
This inference fails with exclusion, a dishonest key or a restored generation. Even a compliant user editing from a stale external base must pass the explicit check.
The useful bit is irrevocable inclusion of this ID and its dependencies in this attempt's W. The model waits for M. Earlier release needs an authenticated inclusion witness in a report the issuer cannot omit.
A signed per-origin prefix would also need non-forking sequence assignment, binding of IDs to slots and a promise watermark. A bare counter, a relay's word or a local arrival time cannot certify it.
* In a star a trusted common durable intake can serialize the boundary and hold the content once. Every client still confirms settlement and the signing restriction.
* Peers can pass bound answers and fetch exact closed inventories. No all-pairs meeting. Each accepting relay includes third-party admissions, even from retired keys. A courier alone cannot answer for an origin.
  [Sync §§1,7](../../work/5-sync.md) positions belong to one source and generation. Done may include parked copies. Bloom proves no absence.

**A stuck attempt costs more than undo.** Ordinary edits on the current frontier need no reply. Old-base writes, mixed-intent controls, old names, activation and pending dependents can wait. Keep originals, reports and growing queues.
Before installation only a durable cancellation mutually exclusive with issue frees a promise. Retry pending work against the installed floor. A crash recovers that record. A timeout cannot distinguish a lost issuer from a delayed M.
A successor needs the same intact exclusive record and authority. Otherwise retain restrictions indefinitely. A stale restore needs external freshness and reconciliation before signing or serving current reads.
The [earlier Manual fallback](../../../experiments/epoch-model/src/manual.rs) fences publication until resolution and requires M in new text's L. Use it where selective checks cannot be enforced, or refuse. No general typing pause is needed under the stated assumptions.

## Why retreat works · plausible_but_unaccepted

Assume trustworthy issuance, authentic closed evidence, honest continuing gates, no rollback, known rules, atomic storage, adequate capacity and no unresolved pin or fork.
Fix **any** C ⊆ C₀ passing both tests in W. If C ⊈ R(o), then C₀ ⊈ R(o), so the same pre-promise evidence would suffice for the original condition (b).
Under the repaired rule, for every d text event o admitted outside W between the local promise and installation, C ⊆ C₀ ⊆ R(o). For every such control u, reach(u) ∩ C ⊆ reach(u) ∩ C₀ = ∅.
Use no provisional mask. Each Undo includes every matching primary of a reused intent in its replay past outside its own H. Follow every Revert chain and apply the fixed horizon at each step.
Adding C to the mask therefore removes no reached primary. The same containment applies to newly named original versions. The final blocked grants were already blocked in the promise.
Controls in W, including any in C₀ ∖ C, require a fresh crossing test at C.
Criticality alone does not imply this. With a then Undo(a) inside C₀, {a} is critical but the undo crosses it. Promise tests cannot certify omitted reports.
No second ballot is needed for a retreat within the authorized interval. Demanding one can prevent issue after the last participant hands over its report and disconnects.
Every admission seen by an honest participant before promising lies in W. Until installation every later one is covered or passes those checks. No protected admission is withdrawn by the switch.
Even one lying ordinary signer cannot force a crossing through an honest gate. Before the receiver promises its own report protects the input. Afterwards uncertified violations wait.
The liar can withhold its private work, obstruct completion or still make permitted edits. Honest replicas agree at equal admitted inputs and decisions. There is no protection against lying custody, reads or issuance.
On a second attempt use the installed B, fresh answers and the old H of each control. A delayed old answer must never satisfy the new roster. Serialize comparable requests too. Return the installed start for a request it already covers.

Compare full and pruned copies after **any** successful switch, for every finite continuation, delivery order and prefix under the same rules, retry schedule, evidence, side inventory and resource outcomes.
Compare delivery replies and Obs, including ordered (insert ID, offset, value, author), tree, control authors and effective reaching pairs, undoers, names, waiting and late inventories.
For each R-closed text view V containing C in the admitted projection the comparison applies to that view too. A join compares the admitted projection only.
Exclude earlier unnamed versions, raw history rows of C, exact export and undo through the floor. Ordinary new editing or undo can of course change pixels.

1. Exterior controls miss C by the tests and the horizon. Reverse induction along targets preserves every effective pair on every primary in C. A delete in C has no victim outside C.
   Permanently hidden old cells stay hidden. A suffix delete can still hide a visible old cell and its undo can restore it.
2. Give each visible old left origin l (including the left sentinel) a gap ending at its immediate **structural** old successor q, even hidden, or the end.
   All suffix bases contain the old nodes. Induct on inserted scalars. First roots after l in an otherwise empty gap of their base are ordered by ID.
   If l has an old right child these are left children of q, which has no old left child. Otherwise they are right children of l with equal right origin q.
   If the base already contains gap nodes, l has a right child, old or new. The insert goes left of the first new node.
   For a new left origin only new children compete. Right origins are new or the gap end, so sibling comparisons survive replacing q by the next visible boundary.
   Later scalars attach on the right. Thus the new forest inside each gap has the same traversal on a chain of visible old cells. Hidden old nodes cannot be left origins. Temporary suffix deletes change visibility only.
3. Induct over W's suffix and each arrival. The facts below rebuild both closures and ranks, levels and control reach by topological induction. Equal parent views give equal gaps and exact victims.
   The same reverse recurrence handles competing cancellations. Moves and grants replay unchanged. Saved partial views plus ordinary replay answer all names. The next action, duplicate and retry preserve the relation.
   At a switch preserve the entire admissible tail. Restart sees the old complete root or the checked replacement. Deleting unreachable data preserves this alternative. Repeat the induction for any finite sequence of starts.
4. Under eventual quiet, online honest participants, fair delivery and scheduling, stable membership, sufficient resources and a feasible boundary, reports, decision and installation can finish. There is no time bound.

Proof debt includes independent review of the gap argument and of the ingress conditions. The Eg-walker paper alone does not prove the undo extension.
The searches separate protocol and replay. No refinement proof to real storage, clients or adoption. No global minimality claim.

## What an ID cannot answer

Keep the Manual validation and audit facts wherever needed. The [smaller image](../../../experiments/epoch-model/src/promise/start.rs) represents some by their inputs.
For each old MAIN text ID retain both direct edge lists, rules version, author and one of primary intent, Undo target key, Revert targets.
Keep visible cells in order with original IDs, offsets and values. Look up their authors in that map. Keep authenticated decisions, other frames, request records, aggregate capacity counters and protected views.
The issuer attests discarded facts. A new member cannot independently reverify erased originals. A commitment binds the image held separately. The eligible history listing starts above C.
Recompute closures, heights, levels, reach and frozen pairs on verified rebuild. Index them for use. Old positions, deleted values, old signatures and primary insert/delete distinction are unnecessary for these observations.
Retain the richer Manual rows or block if a consumer needs more. Under v1 keep every original. This study assumes separate per-repository authority to forget under D6/D15/D30/D31.

| Later question | Answer and witness if omitted |
|---|---|
| Duplicate or returning excluded work | Check exact membership after copy verification. Forget one old ID and a duplicate can look new. Check the whole receipt too. Two independent reviews turn ax into axx. |
| Old undo or Revert | Without intent the gate misses an old delete's undo. An interior Undo by A of B needs undo-any even when A names it with a live target. Guessing own admits it, always refusing loses a legal own batch. |
| Frozen audit | Removing a Revert hides y, breaking an insert at position 1. Different concurrent undoers can give identical text. Keep exact targets and prior horizons for reverse evaluation. |
| Version and authority | A v1 grant depending directly on a non-head v2 text must fail. Dropping an interior auth edge to a grant loses inherited authorization. Collapsing L and R changes the victim of a delete on ab seeing Xab only via auth. |
| Ranks | L height is zero at roots, otherwise one plus the maximum dependency height. R uses parents alone (model roots at one). Losing an edge changes 5 to 4 or 4 to 1. |
| Head shortcut | With full C coverage, text replay height can use the maximum old head height plus suffix parents. A tree event depending only through auth on an interior ID still needs that ID's L facts. |
| Anchors | A name for xy before deleting x reads y if its saved view is missing. Keep original IDs, exact antichain, branch and causal alias check. A local lookup alone depends on arrival order. |
| Rebuild or new member | Pin repository and independently current tip. Verify signed image, exact W and retained frames. Missing z loses a branch. Substituting a letter, offset or author changes text, victim or attribution. A stale signed start can omit a whole cut. |
| Second cut | Start from B, include the previous record and recheck the union. An Undo of y sharing x's intent after freezing x must still reach y alone after a second boot. Never admit a late parent by recutting. |

An exact local dictionary suffices without a second ID list. In the opaque-ID model a header of heads cannot answer arbitrary interior membership. A digest binds supplied answers but cannot supply missing entries.
A single authoritative copy with verifiable lookups trades offline duplicate, admission and settlement answers for waiting on every miss. A false positive loses a fresh edit. A negative on an old ID risks repeating it. No 32-byte lower bound follows.
Keep a returning device's originals, base and edited result until one settlement authority checks the whole request and each ID. Remove committed effects first. Hold ambiguity. The person discards or makes a fresh edit on today's text.
Bind disposition durably to the source across relays. Never reinterpret an old position. No recovery after destruction of the last private copy. Rebuild derived indexes under a new delivery generation, preserving local side records.

**Names before the requested version.** The actual C matters. Save each partially intersecting original's readable attributed text and its tree and audit view, potentially a whole document each. Aliases share it.
Refusing to cross a name costs no snapshot but can block all savings. Explicitly dropping a name loses that view permanently and needs a change to the permanent-name contract.
In all cases preserve identity, frontier, alias evidence and governance history. Mark authorized losses unavailable. Never silently point a name at C.

## Counterexamples to simpler rules

* Announce, wait, delete fails with insert λ, delete λ, then an already signed undo of that delete. Even unanimous receipt leaves an empty start unable to restore λ.
* Promise (b) alone admits that same undo from an excluded or dishonest signer since its base contains C₀. A following delete at zero can then lose its victim. Just x then Undo(x) suffices to violate freezing.
* Provisional masking fails even for an honest writer. With a,b,c of one intent and C₀ = ab, a masked undo of c shows ab. A fork after a forces C = a. Refiltering the same undo now hides b too.
* Concurrent inserts a < b at zero give ab. Starting at a and replaying b at zero gives ba. Cutting only locally lets a deep peer still undo a. Fetching the original on demand is cache eviction.
* Omit a report, a relay contribution or a durable intake guard and displayed x can be absent at install. Losing an ACK is no permission to retry as a fresh command.
* Dropping tail verification admits a restored writer's forbidden Undo(a) even when both reloads show empty text. Switching before verification or deleting under the old root risks losing the last bootable copy.

## Space on paper

[Store audit](../2026-12-22-architecture-audit/store-size.md) and [S1 §§3–7](../../work/2-s1.md). The two traces are different workloads. Columns give stored bytes per op and decimal MB per 730,000 ops, in S1 / Commands order.
Assume all example rows are retired, even though a real single-document cut need not retire every row. A minus in the last column means release in the illustrative layout. Charge replacements below.

| Table | B/op | MB/year | Treatment |
|---|---:|---:|---|
| dag_log | 390 / 483 | 284.70 / 352.59 | − old frame row with forget authority |
| delivery | 33 / 184 | 24.09 / 134.32 | − on generation rebuild only, bounded cache, may already be evicted |
| requests | 0 / 142 | 0 / 103.66 | keep |
| request_chunks | 0 / 91 | 0 / 66.43 | keep, including ordered IDs and outcomes |
| intents | 113 / 113 | 82.49 / 82.49 | − old index, primary keys below |
| ops | 106 / 106 | 77.38 / 77.38 | − retired headers including local times, exact map below |
| history_order | 73 / 73 | 53.29 / 53.29 | − old listing |
| reach_L_op | 59 / 60 | 43.07 / 43.80 | conditional on replacement index |
| reach_R_op | 51 / 60 | 37.23 / 43.80 | same |
| reach_L_node | 0 / 47 | 0 / 34.31 | shared, undetermined |
| reach_R_node | 0 / 43 | 0 / 31.39 | shared, undetermined |
| heights | 41 / 41 | 29.93 / 29.93 | − if derived on load |
| reach_R_chain | 0 / 1 | 0 / 0.73 | shared, undetermined |
| reach_L_chain | 0 / 1 | 0 / 0.73 | shared, undetermined |
| **Reported totals** | **866 / 1,446** | **632.18 / 1,055.58** | rounded Commands rows sum to 1,445 |

Illustrative dense document array, slots below 2³² per B5. ID 32, version 2, tag 1, author index 4, two counts 8, p internal parents at 4 each and q auth IDs at 32 each.
Add 16 for primary intent, or 20 for Undo's target key, or 4 + 4t for t Revert targets. Budget 32 per distinct author, 8 + UTF-8 length per surviving scalar for slot, offset and value.
With p = q = 1 a primary leaves **99** before cells (72.27 MB/year), versus Manual's 155 + 32(p+q) = 219 before control and cell costs. IDs alone would take 23.36 MB and fail.
With one surviving ASCII scalar per row, keep 108 / 341 including requests (78.84 / 248.93 MB). If all listed indexes and delivery can go, subtracting from reported totals gives **758 / 1,105 freed** (553.34 / 806.65 MB).
If all six reach tables cost as before, keep 218 / 553 (159.14 / 403.69 MB), freeing 648 / 893 (473.04 / 651.89 MB). If delivery stays too, subtract its row from savings.
Both scenarios exclude dictionaries, array framing, decisions, controls, snapshots, secondary lookups, side records and staging. Real index replacement under S1's append budget is undecided. No guaranteed positive saving.
Reusable pages need not shrink a file. Budget workspace and downtime, drain transactions, read references and savepoints, then use redb 5.0.0 Database::compact with exclusive access. It can report no further progress. No measurement here.

## Owner choices and recommendations

1. Permit retreat only with explicit consent. Otherwise refuse a changed boundary. Keep named views and block unresolved branches, adoption, folder bases, cursors, comments or readers. This can reclaim nothing.
2. Wait for absent devices by default. Reserve grant exclusion and physical forget for the owner. Accept review of late input and the loss of old exact replies, or pay for the archive and defer on a miss.
3. Let agents request the same command. Today the owner key needs a passphrase. For unattended execution prefer only a document-specific opt-in half policy, independently verified at each peer with revocation checked at issuance.
   A general deletion grant could repeatedly erase all unpinned history and undo on every complying copy. Waiting caps no damage. Do not trust a delegate to invent the start for joiners. Offline copies and backups survive.
4. Remind at a configurable size such as 1 GB. Show eligible bytes, actual version, pins and missing participants. Default off. If enabled choose the greatest safe prefix within half the remaining admitted text frame bytes (4 + body + 64).
   Never round up. Two arbitrarily long independent chains admit no proper nonempty critical prefix. Even equal lengths can miss the nearest boundary by half the history. Say “No safe midpoint. Nothing deleted.”
5. Decide whether to accept the revised ingress, retained facts and old-row loss. No new v1 rights, signed formats or D31 bound on other DAGs follow. Keep the spec and both spike 3 gates open.

## Old cases rerun

H refers to [the study](README.md), R1/R2, T and D to the [four reviews and original fixtures](../../../experiments/epoch-model/RESULTS.md#crosswalk-from-the-four-reviews).
These are rerun fixtures for Manual or the earlier rules. See RESULTS for the additional Promise runs. The shared checks have one implementation.

| Case | Manual outcome and evidence |
|---|---|
| H1, R1.17–18 | reload_without_originals_or_hidden_cells reloads offline and rejects corrupt or incomplete input. No last archive to fetch. |
| H2, R1.12, D stolen grant | late_work_is_quarantined_even_through_auth preserves inside, pending outside, live second grant. No tree-wide seal. |
| H3, R1.2/4, R2.S1, T redundant parents, D two pasts | replay_order_and_critical_versions and old_tree_and_hidden_proposal_remain_owned distinguish the wrong victim and retain all moves. Existing skipped_move_and_competing_reverts still applies. |
| H4, H9, R1.1/6, T walk, T visibility | critical_alone_loses_an_existing_undo, missing_suffix_and_old_range_have_distinct_answers and parallel_deletes_and_frozen_effects. The old lagged horizon and embedded barrier heads cannot arise. |
| H5, R2.B1, T4/5, D downgrade and intent | mixed_rights_and_frozen_chain checks frozen rights. Existing original_coverage and e16_e17_and_version_guard rerun. A pre-cut mixed reach blocks that cut. |
| H6, R1.8/9, R2.B2/B3/S3, T1/2 | lost_ack_relay_and_failed_round and racing_intentions_require_a_common_inventory. Detached reports cannot introduce dangling DAG parents or an own-anchor cycle. |
| H7, R1.13/15/16, R2.B4/S2/S4, T3 | restart_every_record_and_break_each_guard and excluded_work_is_not_a_second_edit. Existing remote, generations_and_lease and receipts_are_not_op_ids exercise old clients. |
| H8, R1.14, T6, D adoption | A cut across a proposal is refused. Reuse after refusal is checked. No partial adoption in this model. |
| R1.3/7, R2.B5, T7 | every_order and delayed_parent_and_decision_arrive_in_either_order check quarantine, wake-up, rejection and independent progress. No promotion by recut. |
| R1.5, R2.B6, T10, D names | reload_without_originals_or_hidden_cells pins the original through two cuts, tests aliases and rejects substitution. |
| R1.10/11, R2.B7/B8, T8/9 | No archive transfer. Retain side copies. Manual has two trim steps and a racing tail. Existing storage_controls and ancestor_fork_after_reclamation check pin, mixed segment and fork hazards separately. |
| D governance and verification | ordinary_input_cannot_install_a_cut plus original version guards. No wire vectors, physical recovery or spike 3 claims. |
