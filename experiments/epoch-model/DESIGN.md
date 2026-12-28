# Reclaiming history · experiment plan

Written before the code for [step 1](../../docs/work/epochs-v2.md). This is an
experiment, with no authority over a format. Keep changes to this plan below.
Rust lets the judge run against the three existing replay kernels in-process.
Use an isolated package, no workspace changes and no new third-party libraries.

## What is being compared

Fix one repository, a finite acyclic signed history, and a total order on IDs.
Model a signature as an opaque copy token that either verifies or fails. Assume
unique body IDs, honest archive receipts, a trusted remote read and settlement
service (D26), fail-stop storage with atomic transactions, and one durable
non-rolling-back root issuance record. Inject violations separately. Model
crash as losing all volatile state. An old backup is a different event.
A restored device cannot act as a current signer until it reconciles externally.
No local checksum can certify freshness (D119).

Write L(o) for the strict past over parents and auth dependencies and R(o)
for the strict past over parents alone. A version is a finite L-closed set of
admitted events. A frontier denotes the union of the inclusive pasts of its
heads. Compare versions by inclusion, canonicalize a cut by maximal ledger
heads, allow redundant ordinary parents. A view projects by branch, then
by document or tree. In v1 a proposal sees itself and MAIN, MAIN sees itself.
Model one document, one tree, one proposal, an implicit common document
creation and fixed scopes except where varied. Reuse of a whole proposal
is a retention probe. Partial adoption and the D96 dispute protocol are out.

Let F0 and U0 be empty. No M0 exists. A unique root seal Mk at a named
anchor names predecessor Mk−1 if any, a cut Fk containing that predecessor
and extending Fk−1, and a monotone horizon Uk contained in Fk. Default
Uk = Fk−1. Pin U before unresolved proposals where needed. Every control c
sees H(c) = union of Uj for Mj in L(c). Undo covers exactly same-DAG primaries
of the target (author,intent) in R(c) outside H(c). Revert names nonempty
control sets in R(c), takes the union of their reach less H(c) and fails
on empty reach. Authorization considers *every* named target, recursively
inheriting its level for the same author, requiring undo-any otherwise.
For each primary independently, a reaching control is effective iff no
effective Revert on it targets the control. This recurrence terminates in
reverse topological order. Effective covering undos hide a primary.

Define E(F,o) recursively on **valid** events. Inside F accept. Outside,
require F ⊆ L(o), and E for every dependency. For C1 also require the
visible projection of F in o's edit DAG contained in R(o), and new
anchors to cover F or witness an equal-version causal alias. First enforce
D30 against seals in the anchor's own past. A valid failure of E at an
installed seal is late. Never take a late event into a successor cut.
A missing parent, a bad copy, a capacity hold, a rejected body, a write
withheld during prepare and a proposal all have different meanings.

* **C0** evicts receipted frames without agreement. A cache miss fetches
  originals or defers the operation. No seals, horizon or late set.
* **C1** repairs the r2/tables design. Require exact barrier heads, eligible
  anchor, receipts and manifest dependencies, writer votes and unique root
  issue. Replace rounds only after durable retirement of the old candidate.
  Keep a replay index, drop old frames and try dropping hidden scalars only
  with stable proof at Uk−1. Preserve visible, anchored, restorable and
  otherwise referenced content (R1–R4), even through a root change.
* **C2** tests the need for the replay cut. Retain complete semantic history
  in columns, even invisible values and skipped moves. Discard receipted
  frame copies. Keep the ledger cut, writer promises and owner seal, try
  detached evidence and a local custody check instead of archive dependencies
  on the seal. A stale replay parent alone need not make a write late.
  Check what this sacrifices, especially storage and future truncation.

## Obligations

1. For each design separately, for every admissible fork-free prefix P at
   which reclaim K succeeds, every finite continuation Q of local actions,
   deliveries (including malformed, duplicate, missing and out of order),
   restarts and further seals, every delivery order and every prefix q of Q,
   require Obs(run(P,q)) = Obs(run(K(P),q)), with identity ID translation.
   Also compare each delivery reply at that step and action construction
   (base, gap and hit IDs). Generate from either view. Equal external limits,
   inputs, available evidence and scheduling of retries are assumed. Test
   loss of evidence separately, including permanent archive outage. A pending
   answer where full can decide fails strict equality. Still compare independent
   work and require equal terminal results after evidence and fair retry.
2. Obs includes ordered visible triples (insert ID and scalar offset, value,
   author), placements and names, per-primary undoers, effective pairs and
   authors in both DAGs, every registered anchor's view by immutable ID,
   and retrievable late and waiting inventories. Replies are separate from
   state and from a durable whole-request ACK. For each original crossing
   B5 stage 7 retain its body and first verified signature locally or under
   exact custody, including side inventory. Late text can be reconstructed
   in isolation with its past. Without it keep the original and label any
   reconstruction from snapshots as a proposal. Never synthesize missing text.
3. For each continuously enrolled honest writer and every proposal to
   seal, no displayed eligible event may be removed by installing the seal.
   Ordinary deletion, undo or branch choice can change pixels. Compare IDs,
   including remote subscriptions and reconnects. Check each still-active
   grant by signer. For every revoked grant g in F, each valid use outside
   F must remain off line after this seal and its successors. No time bound.
4. Each switch and deletion batch must have a verified reload, coverage,
   current roots and tail, no reachable segment removed and no known fork
   anywhere on the chain. Crashes before and after preserve these conditions.
   On a fork retain both and stop destructive work. Per-repository forget
   requires explicit authority and gives up at least exact replay of forgotten
   originals. Exercise refusal and scope. No global erasure assumption.
5. For every finite quiet prefix, with all required honest parties upgraded,
   online, able to settle requests and resolve evidence, fair delivery,
   scheduling, stable membership, no further crashes or forks and enough
   space, a seal should complete. Editing on a healthy current replica never
   depends on contacting an owner or completing a round. An unavailable
   remote host, restored signer or exhausted capacity is a separate case.

## Judge, attacks and budgets

Check full replay from definitions independently of hot state, with
ReferenceText, UndoTextModel and MoveTree as v1 oracles. Compare the
pair-valued extension, branch filter and late classification with explicit
witnesses where v1 cannot answer. Keep the full side out of hot reads.
Perturb each safety rule and require a distinguishing output or invariant,
including all eight C10 rows, E16/E17, the four reviews, two consecutive
cuts, a missing parent and an offline writer. Record old designs that fail
and changes that do not need a rule.

Enumerate small products separately (delivery permutations, quiet rounds
with two or three voters, crash boundaries, faults), without claiming their
Cartesian product. Cap a history at 128 events, a text insert at a few
scalars, each search at 2 million visited states and 20 million steps,
with bounded-depth traversal or bounded explicit storage under 512 MiB
of model data per search. Random runs use fixed seeds. Report actual
dimensions, reductions, counts and commands with the results. Use gtimeout,
one cargo command, three build jobs, no incremental compilation, one test
thread, nice for long runs. Fail on budget exhaustion. Bounded success
cannot certify the unbounded claims. Proofs remain candidates.

## Changes and results

See [the run and counterexample index](RESULTS.md) and
[the study](../../docs/research/2026-12-28-epoch-model/README.md).
The implementation makes the following restrictions explicit.

* A slot is an abstract body identity including any elided fields.
  Slots increase topologically and break all ID ties. Receive order is
  independent. Even equal projected fields in different slots represent
  distinct bodies. Inserts have 1–4 scalars. Nodes are directories.
  Signer, author and intent are small integers. Grant IDs distinguish
  generations, one permitted author per grant. An omitted grant means the
  action has pre-established rights. All modeled grants confer write
  membership. Expiry is represented by revocation. Copies of an ID have
  the same body, token 0 fails verification. There is no byte decoder.
* Eligibility uses the whole edit projection in the event's branch,
  including the hidden events of that branch. The C1 value optimization
  stops whenever there is proposal history. A pure reuse probe brings
  in one source with its dependencies. The model lets a horizon pass
  this probe to stress retention. It does not adjudicate a Decline.
* In C1, barrier shape is tested when using it as evidence. The archive
  signer stands for an authorized role. C2 models checked detached votes
  as the signer set on the seal. Its only dependency is the binding anchor
  with ledger past exactly the cut. The seal predecessor is inferred
  from that past. Detect a valid sibling before comparing with the local
  tip. Retain both signed seals, park new work and serve no current view.
* C0 has one cold replay unit. In C1/C2 permanent registration is for
  eligible anchors. Late originals are kept locally for isolated recovery.
  Hot rows suffice to judge positions by ID without fetching old values.
  C2 has no scalar eviction. The gate checks coverage of removed frames,
  including the kept signature. Inventory transfer checks side status too.
  The model takes a verified receipt as a record of the archive snapshot.
  It does not simulate network proof generation.
* Two quiet rounds exhaust a race between wider reads, ACK, votes, retirement,
  issue and installation with one fixed outbox request per round. The
  request and cut behind each round number are immutable. A vote stands
  for a durable authorization for that round only.
* The durable graph, transaction-level writer guards, semantic deliveries
  and full-history oracle are separate experiments. Their composition,
  freshness after restore, rollback across stores, real scheduling,
  resource limits of a host and actual disk layout remain open.
  The two-arm driver shares admission. It uses independent observation
  and eligibility algorithms and explicit expected replies on selected
  histories. The kernel agreement test is on accepted v1 prefixes.
  These limitations apply to every positive result.
