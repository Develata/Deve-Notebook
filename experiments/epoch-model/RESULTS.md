# Epoch experiment · reproducible results

The package is separate from the workspace. From the repository root, use
the pinned Rust and GNU timeout. No network, product store or trace download
is required once the locked dependencies are available.

```sh
export CARGO_BUILD_JOBS=3 CARGO_INCREMENTAL=0 RUST_TEST_THREADS=1 RAYON_NUM_THREADS=1
p=experiments/epoch-model/Cargo.toml
nice -n 10 gtimeout -k 5s 120s cargo test --locked --manifest-path "$p" -- --nocapture
nice -n 10 gtimeout -k 5s 520s cargo run --locked -q --manifest-path "$p" --bin explore
```

## Counts

41 tests. No counterexample to the asserted properties within the following
products. Tests of false properties succeed by exhibiting the mismatch.

| Product | Prefixes or states | Edges or actions | Completions |
|---|---:|---:|---:|
| v1, accepted nonempty prefixes | 149 | one new op each | depths 1–3 |
| Storage, 2 voters | 181 | 674 | 1 final state |
| Storage, 3 voters | 205 | 762 | 1 final state |
| Writer replacement, 2 voters, per round and sealed design | 57 | 120 | 1 final state |
| Writer replacement, 3 voters, per round and sealed design | 261 | 785 | 1 final state |
| Two seals C1, 2 writers | 1,024 | 5,120 | 1 joined state |
| Two seals C1, 3 writers | 4,096 | 24,576 | 1 joined state |
| Two seals C2, each of 2 and 3 writers | 16 | 32 | 1 joined state each |
| Six deliveries, **each** candidate × writer count | 1,957 | 1,956 | 720 orders each |
| Short seeds 1–2, each candidate | 160 | 160 | 2 |
| Long seeds 1–128, each candidate | 10,240 | 10,240 | 128 |

Output of the longer command (short seeds are included again):

```text
Unsealed seeds 1..=128, 80 actions, checkpoints at 0/20/40/60 Counts { prefixes: 10240, deliveries: 10240, leaves: 128 }
Dual seeds 1..=128, 80 actions, checkpoints at 0/20/40/60 Counts { prefixes: 10240, deliveries: 10240, leaves: 128 }
Ledger seeds 1..=128, 80 actions, checkpoints at 0/20/40/60 Counts { prefixes: 10240, deliveries: 10240, leaves: 128 }
```

### What was enumerated

* [Agreement](tests/agreement.rs) tries every subset of earlier parents,
  separately for text and tree. Six actions per DAG, one intent, first
  author on steps 1–2 and second on step 3. Compare every accepted prefix
  with ReferenceText, UndoTextModel and MoveTree. Extra eight-event tree
  witness for a skipped cycle, an undo and competing reverts. Clearing
  a delete target distinguishes the hot path from the full judge.
* [Disk](src/durable.rs) starts with all original segments. Enumerate
  vote subsets, archive write, durable issue, publication, snapshot write,
  verify, switch, two batches, then repeat from a new durable base.
  Append, mixed segment and changed root can intervene after verification,
  bad snapshot before write, sibling evidence after publication including
  the ancestor in round two. At each reachable state crash, recover from
  that record alone and check boot. Thus 386 restart checks, covering both
  ends of every edge. Restart is a self-loop because volatile permissions
  are never used. Fold the checked new tail into the next baseline.
  Merge equal records, with no writer symmetry. Check an enabled forward
  edge at every quiet healthy nonterminal state. Forward steps strictly
  advance the phase or vote count. No fairness claim about faults.
* [Writers](tests/rounds.rs) repeats a quiet race twice carrying the unique
  terminal record forward, reclaiming between rounds. Precompute p and a
  concurrent x in a remote outbox. Try the cut without x. Interleave
  reads of the wider version, votes, delayed ACK of x, retirement after ACK,
  votes for the wider cut, issue, installation and reads of the sealed
  version. Each download uses the writer's current subscription. No new
  writes in this product. Merge equal durable records, no symmetry.
  Every transition preserves displayed IDs and strictly increases an
  integer rank bounded by the number of IDs, voters and phases.
  Only a published, installed and displayed seal can end a path.
  Cap each run at 4,096 records of up to three writers and two issue
  entries, and 100,000 transitions. As on disk, restart from a durable
  record has no effect. Storage transactions are a separate product.
* [Seal delivery](src/search.rs) fixes writer grants, an insert, delete and
  move. Deliver **every** remaining message once, in every order. Two
  consecutive manifests with anchors, plus votes and an archive receipt
  per round in C1. C2 votes travel in the manifest. Compact at the last
  newly installed seal on a delivery, including when a parent releases
  both. For each arrived subset compare every incoming path's epoch, hot
  rows, states, local frames and union of exact originals before exploring
  one suffix. Ignore old side annotations only in this product, where no
  holder retires and every eviction takes a fresh inventory. For n
  messages this is 2^n states and n·2^(n−1) edges. No corrupted data here.
* [Tail](src/search.rs) uses the same base with three checkpoints, then
  all permutations of a current insert and dependent delete, old undo,
  invalid delete, child of it, and child of an absent parent. Redeliver
  each immediately. Verify explicit outcomes as well as two-arm equality
  and check observations at every prefix. No merging. C0 fetches on
  demand. C1 and C2 have no archive connection during tail delivery.
* Seeded runs start with three grants, 80 actions per seed and four
  checkpoints. A fixed wrapping u64 recurrence chooses from current
  inserts, deletes, moves, anchors, undo, revert and stale input.
  Both sides build the action and agree on the base, position and delete
  hit, alternating the chosen side. Compare responses and observations.
  Actions include unsuccessful attempts. Counts exclude setup, generated
  evidence and immediate duplicates. These are sampled histories.
* Finite bounds apply independently. A 128-bit set addresses at most
  128 slots, up to 512 characters. At most 110 slots in a seeded run,
  256 seeds × 80 steps allowed. The six-message walk has depth 6.
  The largest join table has 4,096 slots, each for at most 18 events,
  two characters and two cuts. Even 5 KiB of model data per event here
  gives 360 MiB. The v1 layers are capped below 4,000 entries per layer,
  three events each. Disk exploration caps visits at 100,000 and edges at
  one million with fixed-size records. Other searches have the smaller
  dimensions above and global assertions in Counts. All are single
  threaded. These are structural bounds on model data, not RSS readings.

## Crosswalk from the four reviews

The [inputs](../../docs/work/epochs-v2.md#inputs) identify the four reports.
R1/R2 use their numbered items, T the tables review, D the deferral
assessment. Symbols below name Rust tests, including negative cases.
Entries describe a candidate's treatment. Some shared checks run in one
candidate only. A dash means the protocol operation does not exist there.
C0 answers involving replay assume an accessible archive.

| Finding and short history | Fixture | C0 | C1 | C2 |
|---|---|---|---|---|
| R1.1, R2 base, T walk 7,12–16. a precedes M, u depends on M | walk, quiet_and_retry | — | closure order, reject {u,M}, re-sign {u} | same heads |
| R1.2/4, T redundant parents, D two pasts. Ledger sees extra X, tree parent height 1 after 3 | stale_replay_is_possible_with_a_log, tree_floor_and_creation | replay old position | late, redundant ancestors OK, missing head fails | delete b, earlier move loses |
| R1.3, T A4. Late undo washed into F′ | evidence_and_late, all_rules_have_a_cost, late_text_and_old_control | no quarantine | reject recut | reject recut |
| R1.5, R2.B6, T10, D anchor. Deleted x, first name with/without M, wrong original, same display label | actual_reclaim_and_anchors, old_alias_and_version | replay by ID | causal alias, stale original isolated | causal alias, concurrent original can qualify |
| R1.6, D U9. One or two undos, same pixels | visible_bits_are_insufficient, skipped_move_and_competing_reverts | replay | retain pairs | retain pairs |
| R1.7, R2.B5, T7. Old invalid delete, child first, repeated waiting input | actual_reclaim_and_anchors, copies_parents_and_limits, missing_at_seal | pending on cold miss | judge before late | same |
| R1.8, R2.B2, T1. Missing parent, own anchor, early vote, abandoned candidate, prior late | quiet_and_retry, replace, lost_ack_and_replacement, missing_at_seal, generations_and_lease | — | separate private evidence and side inventory, retire then replace | same, detached votes |
| R1.9, R2.S3, T issuance. Two devices each see an empty record | replace, all_rules_have_a_cost | — | single owner record | same |
| R1.10, R2.B8, T8. Cut-only handover misses late, missing or concurrent side entry | outage, missing_at_seal, copies_parents_and_limits | exact custody | plus eligible receipt | local exact custody |
| R1.11, R2.B7, T9. Tail, pin, mixed segment or fork races delete | storage_controls, ancestor_fork_after_reclamation | custody only | stop, even after restart | same |
| R1.12, D stolen grant. Old write inside and outside cut | no_bound, generations_and_lease, all_rules_have_a_cost | both apply | outside late | outside late |
| R1.13, R2.S2, D grants. Two grants, one ends, concurrent renewal, IME, stale callback, lost ACK | same_signer_distinct_authors, generations_and_lease, remote | no floor | remaining vote, renew above cut | same |
| R1.14, T6, D adoption. Hidden source first reused after K, then mixed with new text | proposal_reuse, cold_adoption_and_approval | fetch | keep source, branch projection | retain all |
| R1.15/16, R2.S4, T retry. Extra direct ancestor, same ID different signature, compound ACK | evidence_and_late, outage, receipts_are_not_op_ids | copies and requests separate | exact heads | checked detached votes |
| R1.17/18, R2 verification. Identity, boot and tail inspection | walk, crash_each_record | IDs unchanged | abstract boot | abstract boot |
| R2.B1, T4, D downgrade. Revert sees M through grant, mixed frozen batch | e16_e17_and_version_guard, mixed_batch_checks_even_frozen_rights, old_undo_and_revert | empty horizon | reject regression, filter per primary, authorize all | same |
| R2.B3, T2. Receipt reaches only g, extra bad dependency of M | evidence_and_late | — | exclude both | only binding anchor edge |
| R2.B4, T3. Read-only host sends {p,x} after writer signed {p} | remote, lost_promises, incomplete_remote_base | no cut | filter subscription on writer floor | same |
| R2.S1, D moves. Undone creator vs rename, skipped cycle | tree_floor_and_creation, skipped_move_and_competing_reverts | replay | keep creation and log | same |
| T5, D intent. Concurrent second insert shares intent, cancel the cancel | original_coverage | replay | keep actual reach | same |
| T visibility, D text. Frozen and live deletes of one ID, tombstone as right origin | frozen_delete_and_active_delete, walk | replay | frozen delete still hides, acb | same |
| D governance and unknown rules. Reserved v1 tag vs unknown v2 | copies_parents_and_limits, e16_e17_and_version_guard | refuse | version monotonic | same |

R1.18 and R2's physical space and interoperability requests stay with spike 3.
D31 supersedes the historical freeze objection. Signature tokens do not
constitute signed vectors. Display labels play no role in an anchor lookup,
so all anchors can be treated as having the same label. The crosswalk covers counterexamples at model
level, including properties shared across candidates. It does not simulate
the complete rejected drafts.

## Controls that distinguish the drafts

Each negative assertion expects the stated deviation. The normal test
process succeeds when it observes that deviation. Fault switches are in
[epoch](src/epoch.rs) and [durable](src/durable.rs). Other controls substitute
the omitted state or evaluate the old predicate directly.

| Change | Distinguishing result |
|---|---|
| C10 DropRestorable | hidden λ absent for both deleted and undone insert |
| C10 NoLag | control signed via B2 without M2 needs the missing λ at K2 |
| C10 EarlySwitch | bad unchecked replacement fails boot |
| C10 EarlyDelete | old root loses a segment before switch |
| C10 ApplyLate | ax instead of a |
| C10 WrongHeads | accepts an extra ancestor with identical closure |
| C10 Reopen | washed-in late ID, C2 shows sz |
| C10 NoReplay | height 2 passes a height 3 floor, invalidating append-only placement |
| NoLedger, NoClosure | stolen s applies, or child of quarantined s escapes |
| NoOwner, NoVotes, NoAnchor | accepts delegate, omitted active key, or unnamed boundary |
| Ignore the named version, latest U regresses | anchor sees xy but names x, latest U allows undo while union H still freezes it |
| Rebind a full set of votes from p+x to p | ACKed x falls outside eligibility |
| Omit the pin on the last C0 cold input | even a reachable archive cannot serve a |
| SkipEvidence | accepted manifest itself classified late |
| StaleSwitch, StaleBatch, WholeSegment | commits over a pin, a fork or a live tail |
| NoReceipt, LoseTail, ForgetFork | switches without custody, loses ACKed append, resumes deletion on restart |
| Remove H, coverage, delete targets or pair audit | frozen x returns, wrong undo result, wrong visible ID or indistinguishable undoers |
| Drop committed IDs, writer floor or unique issue record | vote misses ACK, px rolls back, two successors |
| ID-only receipt, stale side inventory, request mismatch | wrong signature, missing state, wrong entry cleared if trusted |
| r1 heads, r2 precondition, T replacement | second seal impossible, own anchor blocks, old E blocks a new vote |
| Local alias lookup, collapsed grants, stale backup | order-dependent result, live signer omitted, late draft signed |

A bad protocol predicate may violate a signed condition without altering
text. In particular the direct-head and named-anchor checks have that
kind of witness. C2 deliberately omits the replay floor and value
optimization together. No failed text comparison is claimed for removing
a redundant rule.

## Manual deletion

The [D162 note](../../docs/research/2026-12-28-epoch-model/manual-cut.md) includes the old-case crosswalk, counterexamples and proof debt.
The earlier counts describe earlier runs. The combined package now has 76 tests (55 existing and 21 manual). Run from the repository root.

```sh
export CARGO_BUILD_JOBS=3 CARGO_INCREMENTAL=0 RUST_TEST_THREADS=1 RAYON_NUM_THREADS=1
p=experiments/epoch-model/Cargo.toml
nice -n 10 gtimeout -k 5s 120s cargo test --locked --manifest-path "$p" -- --nocapture
nice -n 10 gtimeout -k 5s 520s cargo run --locked -q --manifest-path "$p" --bin manual
```

No counterexample to the asserted checks within these **separate** bounds. The omission probes succeed when they detect a failure.

| [Two rounds](src/manual/rounds.rs) | States = restarts | Steps | Final records |
|---|---:|---:|---:|
| 2 devices, star | 345 | 660 | 1 |
| 2 devices, peers | 361 | 686 | 1 |
| 3 devices, star | 2,153 | 5,964 | 1 |
| 3 devices, peers | 2,281 | 6,252 | 1 |

* Enumerate all interleavings of one lost ACK settlement, local fences, reports, transfer of reported content, one owner issue, and each device's load, write, check, switch and two trims per round.
  Each device contributes one closed input. Device zero holds another author's displayed work and can accept one further input before fencing. In a star it already holds every client contribution.
  One append from the first installed device can race the second device's switch. The next round factors out the verified common baseline. Identity of a report includes its attempt by construction.
  All writes are atomic. At every reachable record, restart from only that record and check coverage, settlement and tail linkage. Check the switch and deletion predecessors on every edge.
  Quiet nonterminal records must have a successor. Within a round steps, flags and transferred sets only advance. Crossing to the next strictly increases the round number.
  No partial writes, fresh rollback or partitions in that graph. Keep at most 200,000 distinct fixed records (under 32 bytes each) plus their stack, at most two million edges per run including each fault run.
* [Text search](src/search/manual.rs) starts with ab then an independent x at zero, x in any of three gaps, either singleton delete or Undo of ab. Try all three nonempty cut subsets.
  At each usable cut try two more events with all direct parent subsets covering the start, all single c inserts and singleton deletes, Undo of either intent or Revert of one available control.
  Continue only accepted first events. Deliver the pair both ways. Count 8,196 forward prefixes including first cuts and second attempts, 24,296 offers including reverse delivery.
  Compare 32,662 replay-closed retained views after the pair against [the raw judge](src/judge.rs). Recut at the whole text on 7,084 accepted pairs.
* Per writer count 2 and 3, permute six messages after two cuts. They are a current insert, its dependent delete, an unaware undo, an invalid current delete, its child and a child missing a parent indefinitely.
  Check replies including immediate duplicates (uncounted), inventory and observations. Each has 1,957 prefixes, 1,956 edges and 720 orders.
* Seeds 1–2 by default and 1–128 separately use the existing generator and three grants. Generate 80 attempts per seed, in four batches. Start each batch with a cut if progress is possible.
  Compare locally constructed actions from the full and pruned arms. One draw in five substitutes a fork at the start. Redeliver each batch to a second pair in shuffled order.
  Compare each arm with its matching full history at every step and the two final orders after each batch. The long command prints

```text
Manual 1..=128, four batches of 20, two orders Counts { prefixes: 20480, deliveries: 20480, leaves: 128 }
```

Semantic products use Counts (two million prefixes and twenty million offers maximum per run), 200,000 retained-view checks maximum, depth six or less for permutation recursion and at most 90 slots per seed.
The separate antichain fixture uses all 128 slots. At most 512 cells per view, 128 names and 128 entries per audit map. Even at 64 KiB per view, 32 simultaneous replicas/images with 128 views each take 256 MiB for views.
The remaining rows, frames, trees and transcripts are bounded by the same slot count, with short literal payloads and no history queue. The 512 MiB model budget is structural, not an RSS measurement.

### Controls and limitations

| Removed or broken | Observed difference |
|---|---|
| Replay coverage or crossing guard | ab becomes ba, stale delete hits a instead of b, or the restored λ is missing |
| Notice, wait or relay inventory | An intake after the report, a missing report or a third-party ID respectively invalidates the decision |
| Payload transfer or settlement | Named content is absent, or a client fences with a lost ACK |
| Authenticated start | Substituted z or a different author survives an unchecked read. Join refuses both, bad signatures and missing frames |
| Horizon | A post-decision undo hides frozen x. A pre-decision mixed undo can cross a critical cut |
| Check, switch or tail linkage | Unverified publication, deletion under the old root or missing append |
| One durable resolution per source | A second review produces axx rather than ax |
| One issuer or current tip | Two records for one predecessor, or a valid old start on restore |

The two arms share admission. [Pair](src/search/manual.rs) checks raw ledger and parent floors and uses the independent observation oracle, plus explicit replies in selected fixtures.
A child arriving before the decision exposed an error in the comparison itself. Installation woke the child while a fresh peer had only the decision. Compare after transferring the same released admissions. The regression tries both orders.
Review also exposed a malformed anchor that went to recovery only if its unrelated target arrived first. Checking the frontier against the anchor's own past restores rejection in both orders.
The protocol graph assumes its payloads are admissible and a safe boundary exists. The semantic product assumes the agreed inventory and a trusted, scope-bound issuance.
They do not test composition, real clients, files, signature algorithms, sizing of evidence, release of branch pins, full request recovery or the cost of compacting a live database.
