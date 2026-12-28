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

## Third classification rule · Main (study before implementation)

Try to falsify the following independently of the storage question. Fix a
repository and a finite B5 v1 admitted set S, closed under parents and
auth_deps. Use L[o] = {o} ∪ L(o). Work within capacity. A parked, held or
rejected body contributes nothing. Every non-root operation names exactly
one grant (use explicit grants in these experiments). Only Grant and
Revocation use the root. Both revocation reasons count, clocks do not.
Let D(S) be grants named by admitted revocations. A witness in S is a root
op or a use of a grant outside D(S). Define

    Main(S) = ⋃ { L[w] : w is a witness in S }.
    Late(S) = S ∖ Main(S).

Keep every original and all admission facts. No seal, horizon or archive
step. Apply the branch filter to this version **after** classification.
A main-line proposal event need never appear on branch MAIN. The observable
includes the late set and eligible anchor IDs, each read at its own version.
Compare the hot projection with both the full-history judge and a fresh
replay of just Main. Compute witnesses independently in the judge from raw
events, without calling the hot classifier or using its reach index.

### Falsifiable statements

* A1. For every S and all delivery prefixes yielding S, Main is the same
  closed set. Compare equal admitted sets, not intermediate replies or
  arbitrary arrival-dependent capacity holds.
* A2. For every o in S, if its grant is live there then o belongs. For every
  growing chain containing o this persists while that grant stays live.
  Separately test continued membership under a different grant, survival of
  previously displayed IDs at an idle writer, and visible undo effects.
* A3. For every revocation r in S and closed valid T ⊇ S, L[r] ⊆ Main(T).
  Test whether the signer's entire local view must be in L[r].
* A4. For every such r and every use x of its grant outside L[r] in S,
  x belongs iff some witness has x in its strict ledger past. Include
  authorization-only dependencies, wide root ops and later revocations.
* A5. For every execution with immutable ops and non-rolling-back local
  sets, ask if all live writers knowing r and signing only over their local
  Main excludes later entry of x except through a pre-knowledge write.
  Knowledge means admission at signing, never wall time or an inferred
  edge. Try a delayed witness, a second compromised grant, a new generation,
  a root grant over text, intake and anchors. Test this narrower bound:
  fix a finite prefix ending at T and a set D of grants with revocations by
  T. Let P be the union of inclusive pasts of all root and non-D operations
  created through T, including undelivered ones. For every later creation
  by root or non-D, require all its dependencies in its creator's local
  Main, with that set containing revocations of **all** D. At every later
  observer cut also containing them, every eligible use of D must be in P.
  Quantify over all signers including future ones, agents and programs.
  Deliberate imports are exceptions to this premise. Test strictness of
  the bound separately from the stronger claim about the instant of entry.
* A6. For every eligible witness depending on a late x, check promotion
  of its entire past. Try to use this as a selective, durable, authorized
  acceptance record, including across branches and changing grants.
* A7. For every S check upward closure of Late. For each eligible version,
  require identical positions, effective control pairs, delete targets,
  original tree heights, placements and node references under fresh
  replay. For each enlargement by a witness compare replaying the promoted
  past then the witness in dependency order. Test late Undo and Revert,
  their targets, mixed intents, proposal visibility and shrinkage. Check
  representability separately by the B5 byte formulas. No horizon does
  not imply every desired action can be signed.

### Products, controls and costs

Exhaust small labeled DAGs with two continuing writers, one stolen grant,
optionally a second revoked grant, and one root. Vary the writers' parent
sets and revocation pasts. Join equal delivered subsets only after checking
incoming transitions. Separately vary two creators' local knowledge,
including the second revocation. Follow with deterministic seeds mixing
controls, text, tree, anchors and delayed events. Report exact alphabets,
counts and exclusions. Mutate past inclusion, revoked support, dependence
on arrival order and restriction to revocation pasts. Each must disagree
with the independent judge on a specific history.

Per product retain at most 128 events per history, 64 subset slots for
six variable deliveries, no accumulating history queue. Enforce at most
2 million states and 20 million transitions per product, model storage
below 512 MiB by bounded dimensions, single-threaded under GNU timeout.
Do not count a truncated run. The limits above apply to each seed group
as well. No wall-time or allocator measurements.

B. For every admissible row distinguish reversibility (including the
first kept signature, both exact edge lists and the original ID order)
from a guaranteed net saving. Charge dictionaries, primary mappings,
ordering and recovery. Compare concrete paper layouts to the same
S1 baseline as C2. Use the existing table counts only. Test rare values,
deduplication retention and residual page slack against any claimed floor.
No migration or signed rule change is part of this experiment.

## Manual deletion · hypotheses before implementation (D162)

Try a single signed **decision**, with a durable fence before it. Test the
proposed announce / wait / delete sequence against an offline author and
a relay. The order of signing and learning alone need not imply stability.
Use a fresh, non-equivocating owner and an explicit roster that also covers
the hosts of remote writers and any relay whose accepted work we promise
to keep. Assume honest durable acknowledgements. Ask separately what an
explicitly excluded generation can recover. Retain its requests, the old
base and result until settlement or explicit resolution, with one durable
decision per source. No claims about retrieving an unavailable device.

For each finite admitted history W at agreement, fix one MAIN document.
Let T be its text events. Test nonempty C ⊆ T, closed under text parents,
strictly extending the old start, with C ⊆ R(o) for **every** o in T ∖ C.
Try the greatest such subset of the requested version. Test separately
that no existing control in T ∖ C reaches a primary in C, even through a
Revert or when ineffective. A pre-decision undo of a delete is the first
attack. Refuse unresolved retention roots. Test refusal with a proposal
and preserve registered anchor views even when a cut passes their versions.
Do not trade away the frozen pair audit, mixed-target authorization, grant
dependencies across DAGs or the first-class identity of characters.

Model a decision as a horizon C with authenticated, closed inventory W,
including the predecessor, and a commitment to the replacement. For new
text require knowledge of this decision and replay coverage of C. Guard
new names of old versions. Keep off-base input and its descendants out of
current reads, including on retry. Distinguish unverified recovery work
from a validated late operation. Test against full history under the same
rules and exhibit any departure from unrestricted v1 admission. Reconcile
the union again and retire an unissued attempt if a vote reveals a fork
or a crossing control. Compare serial decisions and racing requests over
comparable and incomparable views. Try shortening the protocol by omitting
each of criticality, notice, collection, authentication and freezing.

Try replacing the old insertion tree by a chain of visible triples, retaining
only validation, identity and audit facts plus pinned views for C. Rebuild
the existing suffix from scratch. For every successful cut, every finite
continuation and every delivery prefix compare the resulting Obs with the
independent full judge, and replies with a full copy. Compare generated
actions including positions and victims. Check whether unseen old structure
can still order concurrent edits in the same gap. Try two replacements,
a new device, a stale restore, a bad start, lost settlement and disabled
checks. Count retained facts separately from free pages or file shrinkage.

Use separate bounded products for two and three devices, two decisions,
fences, transfer, installation, deletion and restart at every durable state,
and for small text DAGs, delivery orders and seeded actions. No inference
from the products to their composition. Per exploration cap states at two
million, edges at twenty million, slots at 128 and model data at 512 MiB
by fixed dimensions. Bound queues explicitly or use depth-first traversal.
Use the timeouts and single-threaded settings above. Report dimensions,
counts, old cases, mutations, residual debt and owner choices with results.
No product, format or signed decision changes.

## Smaller manual cut · plan before code

Compare a new Promise candidate to Manual at the same boundary, leaving the
latter available as a fallback. Attack two proposed reductions first.

* Can a writer promise once for C₀, report a closed Wᵢ and keep publishing?
  Try a delayed control reaching into C₀ **with** C₀ in its replay past,
  an omitted relayed input and an excluded or lying origin. Try shrinking
  C₀ to C after an intent crosses that boundary. A provisional horizon
  could mask the very crossing that needs to be tested. For all admissible
  C ⊆ C₀ in W = ⋃ Wᵢ compare the effects before and after deciding.
  Try keeping the old signing semantics until installation. Let a promised
  device take a new event only with irrevocable coverage in W or when the
  event itself passes the conservative checks for every possible decision.
  Test the same conditions on retries, local actions and transfers. Ask
  separately what an additional vote would do to progress after disconnect.
* Can the ID set, replay heads and a visible chain suffice? Try asking for
  the authority of an interior target of a mixed Revert, a frozen audit
  pair, a rule number and a grant reached through a non-head. Compute
  suffix ranks over both relations. Compare duplicates and returning work.
  Keep the Manual facts wherever needed, try a narrower authenticated
  representation of those facts, and load without any old frame. Charge
  per-row costs separately from dictionaries, controls, names and side data.

For every finite successful installation compare every prefix of the same
deliveries on full and rebuilt arms under the **same** revised ingress.
Check the raw judge, stable effects and delete victims, including actions
before knowledge of M, an in-flight tail at switch, joins and second cuts.
Require witnesses against each removed guard or field. Do not claim a
safety failure for a redundant vote. The protocol product must independently
check coverage of actually shown work, retire vs issue, evidence, continued
editing, recovery and one dishonest signer. Use the assumptions and bounds
above per product, also for omission runs. Exhaust small two- and three-party
star and peer schedules with two attempts and restart from each durable state.
Follow the small products with fixed-seed histories. No composition theorem,
storage measurement or authorization to change v1 is implied.

## Cuts in the ledger · before implementation

Test [draft 2](../../docs/work/5b-cut.md) as written. No outside decision
record, fixed roster or trustworthy asker is implicit. A failure of the
draft is an experimental result. Mark additional assumptions separately.

### Domain and readings

Quantify over finite DAGs of immutable signed bodies for one repository,
one document d and its surrounding DAGs. Use the slot and token model
above with a separate, injective ID order independent of slots. Keep
ordinary B5 checks in the modeled slice. A root issues grants for MAIN
and revokes individual grants, possibly concurrently. An authorized
adversary can choose any syntactically possible past, including one
omitting a revocation, a sibling decision or a grant. Honest local duties
are stronger than validation. Let V be any dependency-closed input of
valid bodies, L and R strict as above, T the text of d including proposals.
Distinguish possession, validation against L, admission for display and
authority to transfer. Do not assume every union has a usable start.

Read all three records as repository operations with ordinary dependencies.
For each past V use the set K(V) of keys with at least one MAIN grant in
V unrevoked in V, ignoring time. Only a CUT holder asks. Its key ends
using current authority in its signed past. Each such key, including the
asker, may promise, independent of write capability. Honest hosts cover all
local text heads, observe known governance and control records, settle
remote work and durably serialize promises per key. Count the asker too.
Take replacement as the exception to the open-ask prohibition for each
older still-open request whose signer has no surviving grant. A new ask
closes those requests. Test both cancellation and advancement as ends.
Resolve voiding from both ends and their pasts, never by receipt order.
Report incomparable surviving cuts explicitly. Do not invent a tie break.

For a uniquely resolved history let B(V) be the last advancing start or
empty. A control's reach is the primary set in the undo definition above
with floor B(L(u)). Preserve the signed past even if a later union voids
a decision. For X ⊆ T(V) test all C satisfying

* B(V) ⊆ C ⊆ X, every member MAIN and all its R-predecessors in C,
* for every o in T(V) ∖ C, C ⊆ R(o) and reach(o) ∩ C = ∅
  (empty reach for primaries).

Use maximal R heads in bodies. Seek a greatest such set, reporting none
for an empty family. Require the ask itself safe and strictly advancing.
End at B or at that greatest set for the requested X with all K(V)
promises for this ask in V. Compare the exact ordered visible triples as
an ideal digest. Try changes to the non-text part separately. During a
promise outside its past guard replay coverage and crossing against X,
except at the issuing asker. After decision distinguish included, aware,
unaware, invalid and late, recursively accounting for dependencies.
Try storing a whole decision closure before admitting any waiting member.

### Obligations to try to falsify

1. For every two recipients and every two delivery prefixes with the same
   set of bodies and decisions, after all enabled retries, require equal
   judgements and equal ordered visible triples. Test open promises and
   void ends too. State narrower domains for positive claims. Compare with
   fresh full replay, and independently check gate decisions from raw
   pasts on small products. Rejected input must not become unsent work.
2. For every honest continuously authorized device and every prefix,
   every text ID it has displayed as admitted must remain eligible through
   every extension, counting the represented prefix. Normal deletes and
   controls may change pixels. Include relays, new grants, a host holding
   several keys and a server unable to edit. Attack rollback separately.
3. For every V and predecessor start at most one advancing decision from
   it counts. Also test the stronger irreversible property that an installed
   deletion never requires resurrecting discarded data. Include split ends
   of one ask, replacement chains, theft and disjoint views of membership.
4. For every finite prefix followed by quiet, fair execution with fixed
   membership, honest online parties, sufficient capacity, eventual
   settlement and no further failures, each open ask eventually closes.
   Separate star and direct links, ended grants and unavailable signers.
   Search for maximal blocked states and for progress via cancellation.
5. For each persisted remote request displayed before settlement and every
   continuation including ACK loss and crashes, keep the original or a
   durable outcome, with at most one effect. No promise may omit that
   work. A removed writer needs a live grant before resubmission. Preserve
   unsupported work for explicit resolution.
6. For every successful deletion, subsequent delivery prefix, named
   frontier, second cut and recovery on a new device, can §7 alone give
   the same surviving answers as originals under the stated losses?
   Test IDs, head metadata, one exterior frontier and distinct intents
   with the start. Treat IDs as opaque references, never as data decoders.
   Vary hidden histories with the same retained abstract observations.

Run the old suites and attack the five previously surviving mutations
directly. Separate products for small DAGs, races and two successive
rounds with 2 and 3 devices plus a revoked key. Restart at every durable
boundary. Follow with fixed seeds including multi-scalar insertions.
Per product at most 2 million states, 20 million transitions, 128 slots,
512 MiB of model data by construction, depth or explicit queue caps and
GNU timeout. No claim of exhaustive composition or real disk durability.
Record counts, counterexamples, dispensable conditions, proof debt and
remaining owner decisions in RESULTS and the research note.
