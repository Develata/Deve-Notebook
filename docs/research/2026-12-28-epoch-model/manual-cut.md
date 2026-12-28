# Delete history before a document version · D162 study

1. **The proposed two steps fail.** Insert λ, delete it, then receive an undo of that delete. The critical start after the delete is empty.
2. Keep the undo and its effect. Move the cut back or refuse it, even if the undo came from a device that has now acknowledged.
3. Close old intake on continuing devices, collect their accepted work, then test the requested version against that union.
4. Choose the latest critical text prefix with no existing control reaching back into it. Show the actual start and what survives.
5. One owner decision can bind the inventory, the new start and the undo floor. No separate signed advance announcement is needed.
6. Keep the tree, grants, other documents, permanent names, validation facts and request records. Pins can prevent any saving.
7. A returning device keeps unsent work for review. Reapplying an old position to current text can delete somebody else's character.
8. A verified new member can replay from the start. It trusts the owner for discarded facts and needs an external freshness check.
9. Half means at most half the remaining frame bytes. An arbitrarily long fork can allow zero.
10. This is a sufficient candidate for review. [Finite checks](../../../experiments/epoch-model/RESULTS.md#manual-deletion) give no general proof or release approval.

## 1. Objects and rules tested

Fix a repository, a MAIN document d and a finite admitted DAG W at the decision. Use immutable unique body IDs, a total ID order and authentic signatures.
For each event o, L(o) is the strict past through parents and authorization dependencies, R(o) through parents only.
W is L-closed. A frontier denotes the union of its heads' inclusive pasts, with the edge relation stated. Write T for all d text events in W.
Use [B5 §B](../../work/1b-b5.md) grants and branch visibility and [Undo §§1–5](../../work/1b-undo.md) replay. The model has one implicit document creation.
Assume all d events in W are on MAIN. The probe refuses any text proposal there. Real unresolved adoption, external-file, cursor, comment and reader roots need protection or refusal.

Let B be the previous text start (initially ∅) and X the requested text version, R-closed in T.
Choose the greatest C with B ⊊ C ⊆ X satisfying all three tests, or leave everything intact.
* For every i ∈ C, R(i) ⊆ C. For every j ∈ T ∖ C, C ⊆ R(j). These are the [Eg-walker critical version](https://arxiv.org/pdf/2409.14252#page=8) conditions, applied to replay only.
* For every control u ∈ T ∖ C, reach(u) ∩ C = ∅. Undo reaches matching (author, intent) primaries in R(u) outside its horizon.
  Revert reaches the union of its targets' reaches less its own horizon. Include ineffective controls. The horizon of u is the union of starts named in L(u), hence monotone along dependencies.
  For each reached primary separately, a control is effective iff no effective Revert for that primary targets it. Some effective covering Undo suffices to disable the primary.
* All retention and authority checks below succeed. The code tests proposal exclusion and name preservation. Other pins are preconditions.

Every member of C precedes every exterior element in every replay topological order. Thus candidates are prefixes of any one such order, form a chain and have a unique maximum when nonempty.
On a → {x,y} → m → n, requesting {a,x} permits {a}. Both heads together also qualify absent control or pin conflicts. Test again after collection.

**What must be known.** Freeze the participant list for this attempt. Cover every continuing signer generation, including agents and remote clients, and every service that accepts, acknowledges or shows protected work.
A lease clock or a MAIN transport session alone cannot enumerate them ([authority](../../work/5-sync-authority.md), B5 §B.4). A new member joins above the decision.
For each participant i require a durable fence against old signing, intake, callbacks and subscription changes, serialized with outbox and request settlement.
Bind its confirmation to repository, d, predecessor, roster and attempt. Require W to contain the closed union of all protected IDs through those fences, including work already shown, ACKed, accepted and forwarded.
Drain whole requests and compositions or postpone. Preserve every waiting original and side record. An empty queue proves neither coverage nor settlement.
Collect while editing continues. During final confirmation queue new drafts durably, withhold old-base publication and label them unsent. This can stall publication if the issuer disappears.
If a vote reveals more work, include it and recompute. Retire an invalid attempt durably before reopening. Never retire one that could still issue. No timeout proves exclusion.

* **Star.** If all durable acceptance and reads run through one trusted service, its closed inventory plus each client's fence and reconciled request outcomes suffice. Count work the service accepted from others too.
* **Peers.** Obtain every such confirmation and exact dependency cover, directly or relayed. A relay must cover third-party admissions, including old keys, and carry the origin's fence proof if speaking for it.
  No need for every pair to meet. IDs alone cannot prove transfer of verified content. [Sync §§1,7](../../work/5-sync.md) positions are local, Done can include parked records, and Bloom proves no absence.

One non-rolling-back authority commits a single authenticated M per (repository, d, predecessor), before releasing it.
Bind the attempt, explicit exclusions, exact ledger heads of W including the predecessor in their closure, replay heads of C, and the whole replacement including IDs, authors, audit and pinned views.
The model uses an implicit scope, trusted issuance, symbolic equality for a digest, and a Seal token with past W and cut = horizon = C. Decisions travel separately from ordinary frames.
Assume every participating reader supports the rules and the evidence fits. Direct parents may be redundant. Decision frontiers use maximal elements only.
Treat this as a named start. A real [D6/D15/D30/D31](../2026-11-18-decision-log.md) boundary and authority for physical forget still need owner agreement.
Each deleting peer needs the decision, evidence of those conditions (or the trusted issuer's attestation), verified start and complete retained inventory, including its own side data.
Reload before atomic switch, include or retain every tail, then recheck pins, root generation, reachability and forks at **each** deletion commit. A sibling anywhere stops deletion.

**Continuation.** Preserve W's admitted IDs. For each newly admitted d text event o require M ∈ L(o) and C ⊆ R(o) after dependencies resolve. Every such control sees C in its horizon.
Reject empty reach. Check all Revert targets for type, author and inherited rights even in mixed batches. Check version monotonicity on both edge sets.
Keep the first signature-verified copy of an old or off-base text submission in recovery (Pending). Its dependents cannot enter a later decision by either kind of edge. Redelivery consults durable status.
This is a proposed ingress change. An old invalid delete can give Pending where unrestricted v1 can answer Range. A compact copy lacks that old view. Never certify such a body as valid late.
Current invalid operations still fail. Missing parents park, independent work proceeds and retries run the same checks. No exact old export or general v1 reply equivalence follows.
Uses outside W of grants revoked in W cannot enter d text since M puts the revocation in L. Other grants still work. This gives no repository-wide D31 stolen-key bound on untouched DAGs.

## Candidate proof · plausible_but_unaccepted

For every successful replacement as above, every finite continuation under these rules, every arrival order and every prefix, compare a full and a pruned copy with identical evidence, capacity, faults, inputs and retry schedule.
Assume honest fences and custody, intact atomic records, current single issuance, known rules, immutable admission facts and no unresolved pin or fork.
Start both arms with the same side inventory and request history. A new device gets only the admitted projection, so compare that projection at equal delivered prefixes. It cannot reconstruct private outboxes.
The claim is equal replies under this same ingress policy and equal Obs, including ordered (insert ID, scalar offset, value, author), tree, undoers, effective reaching pairs, registered views and waiting and late inventories.
The same comparison applies to every retained text version V with C ⊆ V closed under replay parents. Exclude unnamed earlier versions, forgotten originals and undo through the floor.

1. **Stability.** In every such V, controls outside C miss C by the crossing check for W and the horizon thereafter.
   For each primary in C, reverse induction on control targets gives the same effective pairs as at C. No delete inside can target a later character.
   Old invisible cells therefore stay invisible. A visible old cell can still be masked and restored by suffix deletes. Keep its exact ID, value and author.
2. **Order.** List the visible cells of C with a left sentinel. In the full traversal give each such l a gap ending at its immediate old successor q, even a hidden one, or the end.
   Every suffix base contains all old nodes. Induct on inserts. A first insert after l with no new node in that gap in its own base joins the other such roots in ID order.
   With an old right child of l these are left children of q (the immediate old successor has no old left child). Otherwise they are right children of l with equal right origin q.
   When the gap already contains new nodes in that base, l has a right child (old or a new root) and the insertion goes left of the first new node.
   For a new left origin only new children matter. Its next node is new or the gap end. Right-origin comparisons among siblings therefore survive replacing q by the next visible boundary.
   Subsequent scalars attach on the right. Thus each gap has the same ordered forest of new nodes in both traversals, even if its roots attach on different sides.
   No permanently hidden old node can be a left origin. A temporary suffix deletion only changes visibility. These gaps exhaust all possible left origins by induction.
   This argument concerns the model's FugueMax traversal. The paper's ordinary edits alone do not establish the control case.
3. **Suffix.** Induct over the remaining events of W and then each arrival. Equal parent visibility gives equal positions and exact delete victims.
   Stored controls retain their reach, levels and authors. For suffix primaries the same reverse recurrence gives equal effects, including competing cancellations.
   Both dependency lists, header facts, grants, creation moves, statuses and counters suffice for the same checks. Tree operations replay unchanged.
   Permanent names with partial old text use saved views. All other readable names project the same retained events. Thus the next local action sees the same base, gap and victim.
   Each retry and duplicate preserves the relation. The next verified switch reestablishes it, so induction covers finitely many decisions.
4. **Delivery and crash.** All protected old admissions lie in W by the fence union. Later work is either above the floor or retained outside current reads.
   With atomic records restart sees the old complete root or the checked new root and tail. Removing only unreachable data preserves this dichotomy.
   If all parties eventually settle and remain quiet, online and fair, a fixed feasible attempt can finish. No bound follows for absence, repeated failures or a permanently pinned choice.

Proof debt remains. No independent check of the gap argument, implementation refinement, cross-store atomicity, real adoption or exhaustive composition of the separate products. The stronger unconditional hypothesis is rejected.
This is sufficiency for a single visible start with the stated retained facts. Some individual crossings might be harmless. There is no global minimality claim across richer representations.

## 2. Removing one condition

Count text events only, suppressing grants, creation and protocol traffic. A cut needs at least one event. A conflict needs another. Losing a deleted value through undo needs insert, delete and undo.

| Omission | Witness and failure |
|---|---|
| Criticality | Concurrent a and b at zero, ID a < b, give ab. Start at a and reinterpret b at zero to get ba. One event has no nonempty proper prefix. |
| Signed advance announcement | Drop this separate signature. A durable intake fence and one final authenticated decision suffice under the hypotheses. |
| Notice or durable fence | A reports a and keeps accepting work. Its next displayed x is absent from the signed inventory. Even with all reports, x vanishes on installation. |
| Wait | A cuts at a before B reports an already shown x. B has to lose current x or contradict the cut. An explicit exclusion changes the promise to B. |
| Relay coverage | The sole holder of x reports only its own a. The author of x is no longer counted. Every member answered and x is still missing. |
| Start authentication | A joining peer accepts z for a, or the same a under a wrong author. A signature on the complete start can replace a signed digest. |
| Freeze | Insert x, then Undo(x) after M. Without a horizon x disappears, contrary to the command. Insert λ, delete it and undo the delete to see actual lost content. |
| Existing controls check | That same three-event history, with the undo signed before notice. Waiting obtains the undo but cannot restore λ from the empty start. |
| Durable disposition | Two relays review the same unsent x independently. Current a becomes axx. Request IDs alone may differ. |

[Git shallow](https://git-scm.com/docs/shallow) stops a local traversal. Here a peer can still undo x on a deep copy, while the shallow one freezes it.
Keeping a fetchable deep authority allows cache eviction with unavailable reads on a miss (history 1). It does not implement irreversible deletion.

## 3. Two commands

Recompute the later candidate on the preceding start and all retained work. No regression. For comparable requests, return the existing start if it already covers the request, else retry on the new predecessor with confirmation.
Locally critical incomparable cuts exist on partitioned copies (one insert each). Neither survives union. Do not take their union as permission to delete more than requested.
Anyone authorized to request may race. Serialize decisions as above. A deterministic winner learned after deletion cannot give either loser its originals back.

## 4. Other references and recovery

* **Names.** Keep original anchor IDs and saved views for partial old projections, including tree, attribution and control state. Aliases must witness the same original, branch and frontier in their past.
  Reject new below-floor names that see M without such a witness. For an unaware name check that its frontier lies in its own past before routing references to d to recovery. Never retarget a name to x.
* **Undo and proposals.** A new Revert solely of a frozen undo fails. A mixed batch can succeed only with full rights. Do not trim an unresolved branch or its reusable source. Refusal costs availability.
* **Excluded or restored device.** Keep its original copies, base and edited result locally. Disable old signing and current reads until a fresh external decision and generation reconcile.
  Query the whole request, then each original ID including deleted ones. Never repeat a committed effect. Leave uncertain cases waiting.
  Show confirmed excluded material as unsent. The user discards it or makes a newly authorized edit on today's view. Atomically bind the result to its source at one settlement authority, even across relays.
  The probe covers one source per decision. Ambiguous composite changes need review with committed effects removed. A recovered edit has a new ID. No promise survives destruction of the last offline copy.
* **Damage.** Rejoin from a peer with a pinned repository and independently current tip. Check the complete image and retained frames, fetch the suffix, then rebuild derived indexes with a new delivery generation.
  Preserve local request, pending and unsent records separately. Missing evidence stops repair. A stale but authentic backup cannot prove freshness or recover a lost final commit (D119).

## 5. Half and the reminder

For remaining admitted d frames use positive framed lengths (4 + body + 64). Count neither indexes nor requests. At a configurable threshold such as 1 GB show total, eligible bytes, actual start, pins and waiting devices.
With the switch off by default, do nothing automatically. When enabled choose the greatest safe prefix weighing at most ⌊total/2⌋. Never round up silently.
For every n ≥ 2, n incomparable inserts have only the empty and full critical versions. Two arbitrarily long disjoint chains suffice too. A proper nonempty closed prefix misses an event on the other chain that does not follow it.
Even counting equal weights the distance to the nearest boundary can be half the history, unbounded in bytes. Say “No safe midpoint. Nothing deleted.” Show the blocker and retry on change.

## 6. Authority

Today B5 grants have no deletion bit. Under D15 the owner key would seal, requiring the passphrase. A person, agent or setting can request the same operation, but unattended execution then waits.
A separate right must cover a specific document, predecessor, effect and revocation check at issuance. A mere TEXT or UNDO_ANY grant cannot imply it.
If trusted directly, even an honest-looking delegate could choose the tip repeatedly and destroy all unpinned history and undo on every complying device. Waiting proves coverage, gives no veto and caps no loss.
If allowed to attest unchecked starts it could also lie about current text or authors to joiners. Require verified reconstruction and keep exclusion and exceptional forgetting with the owner.
A command cannot erase offline copies, backups, receipts or other people's exports.

## 7. Cost on paper

Use [S1 §3](../../work/2-s1.md) and B5 widths. One illustrative layout groups admitted MAIN rows by document. The counts below are for a paper layout.
* Each removed operation leaves 155 + 32e bytes for ID 32, rules 2, kind 1, signer, author and grant 96, intent 16, two counts 8 and e direct edges. Rebuild closures and heights.
* Each control adds level 1, reach 4 + 32r for r primaries, and Undo target 48 or Revert targets 4 + 32t. Keep horizon records. Pair storage can grow quadratically.
* Each visible scalar adds 36 for ID and offset plus 1–4 UTF-8 bytes, with author from its row. Runs could share origins. Charge pinned views separately, potentially a whole view per anchor.
* With two edges, an insert of b bytes costs 387 + b in dag_log. The replacement above costs 219 plus surviving cells. One ASCII scalar gives 388 → 256. Five surviving give 392 → 404.
* Also budget decisions, local timestamps, counters, derived indexes, staging, receipts and side data. [One command trace](../2026-12-22-architecture-audit/store-size.md) spent 233 bytes/op on requests and chunks alone. No positive saving floor.

Free rows become reusable. For an actual file shrink allow extra working space, stop users of the store, drain transactions and read references and resolve persistent and ephemeral savepoints.
Run redb 5.0.0 Database::compact with exclusive access (checked in its src/db.rs). It can report no further progress. Measure the resulting file separately. No storage experiment ran here.

## Old cases rerun

H refers to [the study](README.md), R1/R2, T and D to the [four reviews and original fixtures](../../../experiments/epoch-model/RESULTS.md#crosswalk-from-the-four-reviews).
The whole original suite runs too. This table distinguishes reused checks from new manual cases and inapplicable mechanisms.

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
| R1.10/11, R2.B7/B8, T8/9 | No archive transfer. Retain side copies. Two trim steps and a racing tail here. Existing storage_controls and ancestor_fork_after_reclamation check pin, mixed segment and fork hazards separately. |
| D governance and verification | ordinary_input_cannot_install_a_cut plus original version guards. No wire vectors, physical recovery or spike 3 claims. |

## Owner choices

1. Prefer waiting with explicit owner-only exclusion. A missing device can delay reclamation indefinitely. Exclusion costs automatic merging and needs local recovery material and centralized settlement.
2. Prefer owner confirmation for arbitrary cuts. For unattended half-cuts authorize only that policy at opt-in, with independent checks at each peer and no automatic exclusions. This adds a right, revocation handling and risk on every participating copy.
3. Prefer preserving named snapshots and blocking unresolved pins. This may reclaim nothing. Authorize loss of exact signed originals explicitly per repository, or keep an archive and its cost.
4. Prefer retaining stale submissions for review. This gives up exact historic validity replies. Keeping those requires more replay facts or a fetchable archive. D31 protection outside this document remains a separate release question.
