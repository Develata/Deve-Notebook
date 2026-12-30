# Rules 2 · adoption, one decision for a whole undo, and fixed forks

**Rules 2 after D177–179.** D179 settles the six amendments to the signed baseline at `3f72f29bc`.
Gemini has read it twice. §10 A begins with two repairs of the [annex](adoption-store.md): the messages that carry a line, and no rows for ordinary events. A separate decision freezes bytes after acceptance. [ADR draft](../adr/0030-rules-version-2.md).
[Gate and examples](adoption.md) · [decisions](../research/2026-11-18-decision-log.md) · [model](../../experiments/adoption-model/DESIGN.md).
Proofs are candidates pending independent review. Bounded runs are finite evidence. [Op v1](../adr/0025-op-v1.md) stays frozen.

## 1. What a version means

Fix a pinned repository and finite admitted history within capacity. Apply [B5](1b-b5.md) with D36, [undo](1b-undo.md)
and the [kernels](1a-semantics.md) except as stated for prefix 2. Dispatch by each body's prefix.

- One signed body is one event o. L(o) is its strict past through all parent sets and auth_deps. L⁺ includes o.
  ↓F is the union of L⁺ over F. A version V = ↓V has heads max_L(V). L-height counts edges on a longest path.
  The unit of membership, waiting, rejection, admission, naming a version and sync is the event. An item has no version.
- A primary is an Insert, Delete or Move. A control is an Undo, Cancel or Mask. Old Undo and Revert project as one
  Undo or Cancel at index 0, including a Revert of several targets. A Decision holds several independently
  addressable controls or one control. An address is (event ID, **global** item ordinal from zero).
  All items read the same past. No sibling can be a target. A receipt and other Repository events have no replay projection.
- A text or tree event x projects once on each touched target d. Write x[d] for the event ID with just d's parents
  and items, retaining global ordinals. A primary has one projection. The replacement for F4 is that every
  parent ID in d's group projects on d. Follow only those edges for strict replay past P_d(x), heads max_Pd
  and P-height (1 + maximum parent height on d, empty maximum zero). Never switch targets at a shared ID.
  One item on d can name only items or primaries in P_d(x). L contains all projections, including the other parents.
- A primary piece is a Unicode scalar of an Insert, a target of a Delete in visible order at its own P, or one Move.
  Pieces of a control event are its items. Use (OpId,index) for either, disambiguated by kind. Keys are (author,intent).

**A single view.** Line 0 is MAIN. A legacy nonzero branch is a proposal. A fork f is the full ID of its creating
receipt. It exists at V iff that receipt belongs to V. Branch always means original line. Let X_b(V) be all native
text, tree and Decision events of b, including hidden ones. A receipt r has source s, frontier F and destination b.
Creation has destination f = id(r). Use the following equations, restricting to a target only after taking the view.

```text
B(V,b) = X_b(V) ∪ base(V,b) ∪ ⋃ A(r) over receipts in V to b other than creation
base(V,0) = ∅       base(V,proposal) = B(V,0)       base(V,f) = A(creation of f) if created in V, else ∅
A(r) = X_s(↓F)     for proposal s into MAIN
     = B(↓F,s)     otherwise
M(V) = B(V,0)
```

Receipts go to MAIN, an existing fork, or a fresh fork. Proposals always follow MAIN. An import has one
explicit source. A fork of a fork takes its parent's selected view once. Neither later MAIN work nor an auth edge
to it adds it to a fork. An incoming receipt in V does count, however it arrived. A start's own Repository
parents or later grants can know more than ↓F. Only F supplies its data.

Keep D177 for a proposal into MAIN. Suppose A undoes MAIN's “still” and writes “yes” knowing that Undo only
as evidence. Approving the latter head brings the Undo too. Charging only for the edit and showing “yes still”
would omit part of the reviewed proposal. Compare must show the whole closure and its price.

**Closure.** Induct on the size of V, evaluating MAIN before following proposals. Each A reads a proper subversion
inside L(r). Taking a larger closed cut keeps every native event, recorded start and import, so B is monotone.
For native x its required parents on every d and every Doc creator belong to B(L(x),b) by §3, hence to B(V,b).
A full source view is already closed under these requirements by induction. For X_s(↓F) into MAIN, native
requirements of each x in it belong to X_s(↓F). All others are in M(L(x)) ⊆ M(L(r)) ⊆ M(V).
Following MAIN preserves closure. All unions use whole IDs, so any projection's version brings the entire event,
even if the reader loads just d. With v1 alone this is B5 §B.3.

### Replay on one target

In §§1–9 P means P_d on the item's target. A control acts iff no acting Cancel lists its address.
An Undo covers all primaries of its key in P, including hidden ones of other origins. A primary is undone iff
any acting Undo covers it. A primary piece acts iff present, not undone and under no acting Mask.
Mark targets of acting Cancels in reverse P order, then collect Undo covers and sweep Mask intervals per primary.
Strict past references make the marks exact by reverse induction. At each offset process ends before starts.

Fix Insert origins and Delete targets once at their respective P by induction on P-height. The first scalar's left
origin is the preceding visible scalar or root. Its right origin is the full successor including hidden nodes or end.
Later scalars are right children of the preceding scalar with the first right origin. Keep the full FugueMax order.
Emit each acting inserted scalar with zero acting deletes targeting it. Hiding a parent leaves its children.
Replay acting Moves by (P-height,OpId), retaining v1 self and ancestor tests. Skipping, masking or undoing a
creation still defines the node and kind. Later moves may place it. Removing a Move can enable a skipped Move.

## 2. Bytes

[B5 §§A.1–6](1b-b5.md) apply. Unsigned fixed widths, big endian. Numbers after fields count bytes.
Tags are hex. A set is a u32 count then strictly increasing unsigned lexicographic elements, a list a u32 count
then elements. Addr order is raw ID then numeric index. Consume every byte. Under prefix 2 use

```text
u16 rules | repo:32 | target | line | signer:32 | author:32 | grant | intent:16
set<32> parents | set<32> auth_deps | u8 tag | fields
target = 00 Repository / 01 Tree / 02 Doc DocId:32 / 03 Decision
line   = 00 BranchId:16 / 01 creation:32 / 02 Fresh
grant  = 00 absent / 01 OpId:32
06 Decision = list<group>
group = target | set<32> parents | list<item>
item  = 00 Undo actor:32 intent:16 / 01 Cancel set<Addr> / 02 Mask op:32 u32 from u32 to
Addr  = op:32 u32 index
13 Receipt = source:line | set<32> frontier
```

06 replaces Decline. Every maskable piece can be refused in the same decision as a cancellation.
Use target 03 with empty envelope parents for 06. Exactly one nonempty group per touched target, Tree then
increasing DocId, each with nonempty parents. A parent may recur across groups. Evidence is disjoint from
their union. Within each group sort Undo by key, then at most one Cancel with nonempty targets, then Masks
by (op,from). Keys and addresses are unique within their lists. Use maximal disjoint runs [from,to) per op
(nonempty, no touching). Mask one Move with [0,1). Repository 13 uses Repository parents. Fresh is valid only
as its destination and identifies a new fork without a self-reference. Full typed IDs prevent aliasing any legacy proposal.
Both kinds use one Some(grant) and a non-root author. 04/05 keep their fields. 05 can target only 04/05.

For a prefix 2 Grant replace the scope and capabilities of [B5 §B.4](1b-b5.md) with
`main:u8 | proposals | own_forks:u8 | set<32> forks | caps:u16`. Both flags are 0 or 1.
Keep selectors 00–02 exactly. Even “any” covers proposals alone. A nonempty scope selects at least one
of MAIN, proposals, own forks or named forks. Named IDs need no content dependency at issuance.
A fork matches if named by creation ID or if own_forks and the **op author** equals the creating
author, across devices. A start needs own_forks. Allow zero caps only with own_forks. This enables
creation without edit rights. Keep S2 §6.3 for local aliases. Add ADOPT = 0x0020 requiring main=1, allowed mask 0x003f.
One Grant can cover all four choices. Revoking it ends them together under B5's signed-past rule.
Other live grants still stand. Revoking a device must still cover each such grant.

Keep the enrolment request and its digest at B5 version 1. It requests only MAIN, proposals and nonempty
v1 caps (mask 0x001f). Default both fork fields to empty. Only explicit owner widening under §B.5
can add fork scope or ADOPT at approval. Show all final fields. A standalone grant needs no new request.

**Writer rule only.** Choose 04 for one Undo and 05 for one Cancel naming only 04/05 on one target.
Otherwise use 06. Equivalent 06 bodies pass admission. For every kind emit 1 whenever equivalent.
Emit 2 for a new kind, scope, bit, fork reference or v2 dependency. A v2 reader accepts legacy payloads
under the typed v2 envelope with the Grant layout above. Under 1, 06 is malformed payload, 13 reserved, ADOPT malformed caps.
20–22 stay reserved. Direct dependencies never regress (D31).

**Sizes.** Body limit 1,048,576 bytes. For encoded line width w (17 or 33, also 1 on a Fresh receipt), a granted 06 costs
`161+w + 32e + Σ(9 + 32[Doc] + 32p + 49u + 5[c>0] + 36c + 41m)`.
e counts evidence. Each group contributes p parents, u Undo keys, c Cancel addresses, m Masks.
13 costs `161+w+width(source)+32(n+|F|)` for n parents plus evidence. Count repeats across sets.
Two legacy lines fit 32,761 IDs in total. A key on two targets uses one Undo on each.
At w=17, one parent per group carrying all evidence, 8,593 documents fit one key each. One Doc fits 21,394
keys, Tree 21,395. One Doc with 29,120 cancellation addresses fills the body exactly, as do 21,384 keys
and 14 addresses together. One more fails. Charge real evidence before signing. §6 never silently splits.

Frame = u32 body_len, body, signature:64. OpId = SHA-256 of ASCII `deve-notebook.op-id`, NUL, body.
Sign ASCII `deve-notebook.op-sig`, NUL, body per B5 §A.5. Length and signature stay outside the ID.

### Connected vectors

[Full bodies, IDs and signatures](../../experiments/adoption-model/tests/rules2-vectors.txt) · [print](../../experiments/adoption-model/tests/vectors.rs)
· [verify](../../experiments/adoption-model/signatures.py). Extend B5 §F R1. Intent = ASCII row letter ×16.
G,H,J,O use root, I uses K/A/g2, other rows D1/P with G unless noted. J and O are separate Grant examples.
ID prefixes below are display only. [Store and wire vectors](adoption-store.md) use the same IDs.

| Row | Bytes | ID prefix | Meaning |
|---|---:|---|---|
| G | 308 | 82ecea3d3f | Grant D1/P MAIN, any proposal, own forks and all six bits |
| I | 255 | 06608c3fed | v1 Insert(3,“甲🙂乙”) after k1 on B |
| D | 333 | 194bb78ebb | g1, Mask k1[0,1) and I[1,2) on B in ID order |
| R | 291 | 056a7ccbaa | B {D} into MAIN, `ab甲乙` |
| F | 243 | 8eb7c00cf6 | Start from MAIN {t0} with R as parent, `ab` |
| H | 308 | a7558de747 | D1/P OWN only on named fork F |
| U | 438 | 5e6552c28a | F, undo P's Tree key 6 and Doc key 7, unplaced and empty |
| C | 276 | 37b9c49460 | F, cancel (U,0), placed empty |
| E | 372 | 296e2a5125 | H, cancel (U,1), `ab` |
| T | 339 | 063cb5b972 | Bring MAIN {R} into F, `ab甲乙` |
| X | 275 | 75cca7e16d | F {T} into MAIN, same characters once |
| J | 308 | c84a82e3da | Combined MAIN, any proposal, own forks and F, all bits |
| O | 276 | 9615cae02a | Start without edit rights, own forks and zero capability bits |

## 3. One admission order

First failure, rows then clauses left to right, groups, items and addresses in wire order **within each check**.
Keep B5 §A.7 subchecks and state table otherwise. Use only the pin and admitted L(o) after stage 7.

| Stage | Ordered checks |
|---|---|
| 1 | Missing length, remaining ≠ body_len + 64 in u64 or body_len < 2 → copy-refused `Malformed{framing}`. |
| 2 | Zero → `Malformed{rules}`. Unsupported → copy-refused `UnsupportedRules`. Prefix 1 takes frozen B5 through 12. |
| 3a | Size → `Malformed{size}`. Decode in wire order, bad field → `Malformed{field}`, reserved → `ReservedKind`, unordered Revert or Cancel targets → `InvalidRevert`. Leftovers → `Malformed{trailing}`. |
| 3b | Wrong target, grant option, author, line or envelope parents for kind → `Malformed{combination}`. Overlapping parent and evidence sets → `Malformed{deps}`. |
| 3c | B5 predicates with §2 scope and capability checks (`Malformed{scope}`, `Malformed{caps}`). Empty or unordered groups, wrong group target, empty group parents/items, duplicate or unordered items, repeated Cancel → `InvalidDecision`. Root Undo author → `Malformed{undo-target}`. Empty Cancel → `InvalidRevert`. Bad runs → `InvalidDecline`. |
| 3d | 13 with Fresh source, self-transfer, or destination a following proposal → `InvalidSource`. Empty F except creation → `EmptyFrontier`. |
| 4 | Different repo → `WrongRepository`. Grant to root → `Malformed{grantee}`. |
| 5–6 | Identical kept signature → `duplicate:<state>`. Otherwise B5 strict verification or copy-refused `BadSignature`. Verified duplicate keeps first signature. |
| 7 | Union all parents and evidence. Rejected → `DependsOnRejected`. Else held → hold `DependsOnHeld`. Else absent or parked → park `MissingDependency`. |
| 8 | Higher direct prefix → `RulesVersionRegression`. |
| 9a | Existing fork line or source lacks its creating 13 in L → `UnknownFork`. Any parent without the group's projection (or wrong ordinary DAG) → `WrongParentDag`. |
| 9b | For each replay target, any parent outside B(L(o),line) → `BranchViolation`. Creator missing there or not New Doc → `UnknownDocument`. |
| 9c | 05 must name only 04/05. Cancel may name any control item. A disallowed kind, bad ordinal or target outside this P → `InvalidRevert`. Revocation of anything except a Grant in L → `InvalidRevocation`. |
| 9d | Each Mask must name a primary of its original line in that P, off MAIN, else `InvalidDeclineTarget`. Then to > piece count → `DeclineOutOfRange`. |
| 9e | Anchor F outside L → `InvalidAnchor:NotInPast`, then not L-antichain → `:NotAntichain`, then invalid line cut → `:NotVisible`. Receipt fails the source checks below → `InvalidFrontier`. |
| 10 | §4, first `Unauthorized` reason in B5 order RootOnly, RootCannotWrite, GrantNotInPast, NotAGrant, SignerMismatch, AuthorNotGranted, BranchNotGranted, CapabilityNotGranted, Revoked. |
| 11 | Per target at P, B5 OutOfRange, EmptyUndo per key, UnknownNode (child first), NotADirectory. |
| 12 | On every Doc, totals of events, inserted scalars and parent links after addition must each be < 2³²−1. Else hold `CapacityExceeded`. Count each group once and each of its parents once. Otherwise admit whole. |

At 3a check counts against remaining bytes divided by minimum width before allocation. Check raw order before
collection, B5 lengths and UTF-8. Use field names line, source, frontier, parents, items and proposals.
For v2 Anchors and explicit line reads require the line to exist at ↓F, each replay head in B(↓F,line) and
each receipt head addressed to that line or to MAIN for following proposals. Governance heads remain evidence.
A receipt requires F ⊆ L(r). For proposal → MAIN every head must be native source data. Otherwise require a valid
source line cut as above. A fork source must include its creation in ↓F. Redundant receipt ancestors are legal.
For transfer **into an existing fork** from a non-MAIN line, every original MAIN event brought over must already
belong to B(L(r),destination). Otherwise take the chosen MAIN cut explicitly first. Never infer transfer from evidence.

Stages 2–4 and copy refusals leave no new record. Store one verified frame and one outcome for 7–12.
A held Doc still runs through 10 then holds the entire event before 11. Only 12 starts local Doc holds.
Persist them and recheck every affected waiter from 7 on each dependency change to quiescence (S1 §6).
No projection of a parked, held or rejected event contributes a head, stream change or version.
With common pin, supported decoders, identical available bodies, unique IDs and one valid signature per retained body,
induction on L gives identical settled judgments within capacity. Stage 7 combines fixed dependency results,
including missing leaves. Stages 8–11 use only the resulting past. Local holds and transient states can differ.

## 4. Rights and inherited approval (D176)

For non-root writes one live Grant named in L(o) must cover signer, author, destination and **all** required capabilities.
No pooling across groups. Use B5 §B.4, including revocations in L(o) alone. Clocks and labels never decide admission.
Compare ActorIds even under co-signing. Levels are none < OWN < ANY (UNDO_OWN, UNDO_ANY).
For a control c, edge(a,c) is level(c) if a wrote c and ANY otherwise. Empty maximum is none.

| Operation | Requirement |
|---|---|
| Insert, Delete, Move, Anchor | TEXT, TEXT, TREE, ANCHOR as before, scoped to the actual line |
| Undo | OWN for one's own key, ANY otherwise |
| Cancel | maximum edge(author,target) over named items |
| Mask | ANY on its original non-MAIN line |
| Control event | maximum item level, plus ADOPT on MAIN iff any item is guarded |
| Start | own_forks alone. Fixing an initial view changes no existing line |
| Transfer | MAIN needs ADOPT. An existing fork needs TEXT for new Doc projections and TREE for new Tree projections, either if nothing enters. Both add max edge(author,c) for crossing non-MAIN controls c in the priced set below. No source scope |

Price **all** A(r) on MAIN, even inactive or previously taken controls. At an existing fork price only
new data A(r) ∖ B(L(r),destination), compared to the signed union of heads. A repeated import adds no duplicate.
A MAIN-origin Undo comes with a MAIN update at writing cost alone. If Bob undoes MAIN's “still” on his fork,
Alice importing that Undo needs ANY. TEXT alone cannot bring a move to Trash.

At any first arrival of a non-MAIN item on MAIN, §1 supplies a receipt into MAIN containing its original ID.
Every earlier fork start and import carried that same ID, author, crossing and level. Thus however many
relays precede it, that receipt checks ADOPT and every crossing edge in its full source. Cancelling a control
across lines crosses too. No cheaper intermediate step can authorize the final admission.

**Record per item, never per sibling.** Every non-MAIN control is guarded. On MAIN an Undo is guarded iff
its cover contains a hand correction, a Cancel iff any listed item is guarded. A hand correction originates
off MAIN and is a Delete targeting a scalar another author inserted on the same original line, or a Move
of a node another author moved there in P. Count creations, skipped, masked and undone moves too.
Compute these bits from signed history, independently of grant contents and relay path.

An Undo crosses iff any covered primary has another original line. A Mask never crosses. A Cancel crosses
iff any named item comes from another line or crosses. Reuse v1 reach (union of Undo covers, empty for Mask).
A Mask and its local cancellation cost ANY at origin. MAIN already needs ADOPT to import them.
Undoing a MAIN edit on a fork crosses even after a second fork passes it along. A later MAIN cancellation
of a Mask requires ANY and ADOPT through every generation. One guarded sibling makes the event an approval
without raising the cost of later targeting an unrelated sibling.

**Independence.** Receipts into MAIN fix its imported membership with their signed sources. All refusals
and Undos covering hand corrections are guarded. Every canceller of a guarded item is guarded. Reverse induction
therefore fixes their effectiveness and §5 refusal status from imported data and guarded MAIN decisions.
An auth reference alone cannot adopt a proposal. Stage 8 excludes v2 ancestors of admitted v1 events.

## 5. What a review says

Fix V and piece p of an event originating off MAIN on b. A refusal is a Mask naming p or, for a control,
a Cancel on b by a different author listing p. A refusal is live in a view iff present and effective there.
Use the item address for the refusal and the event ID for an approval.

- Status is pending if absent from M(V), declined if any live MAIN-view refusal, adopted otherwise.
  Return every live refusal and author. Report activity and actual visibility separately. An author can
  withdraw their own primary without changing its status. A refusal on b reaches MAIN only upon adoption.
- Approvals z are receipts into MAIN and MAIN control events with at least one guarded item. Evaluate
  all siblings together. Keep means p acts in M(L⁺(z)), refuse means status there is declined. Dispute iff
  L-maximal approvals in V keeping or refusing p include both, or p acts in M(V) and none of those maxima
  keeps it. Even an approval of another piece can settle a dispute it observes.
- Fix p. hide(t) iff t is an Undo covering p's primary, a Mask naming p or a Cancel listing p or any item with show.
  show(t) iff t cancels any item with hide. Follow addresses in P regardless of activity.
  new(z) = A(z) minus M(L(z)) for a MAIN receipt and {z} otherwise. An event z releases p iff new(z)
  contains p's original event or an event with a show item.
- For acting p report releasing approvals keeping p with no later refusing approval in V. If empty return **all**
  releasing approvals in V marked joint. A minimal adopting receipt releases p. Otherwise inactive pieces have
  no approvers. Keep (event,author,signer,grant) for originals and approvals separately. Display by G7.

### Deleted text (D96.4, engine only)

vis(V) contains CharIds inserted off MAIN and visible in M(V) regardless of placement. U(V) restricts them
to targets of a non-MAIN Delete undone there at an unmasked slot. Insert and Delete origins may differ.
For each entire MAIN control event o compute

`U(L⁺(o)) ∖ (vis(L(o)) ∪ ⋃_{z ∈ L(o)} (vis(L(z)) ∪ vis(L⁺(z))))`.

If nonempty require ADOPT in its named grant before signing. Use the actual unsigned event with that grant,
including joined pasts. No intermediate item prefix, parent-only approximation or current tip substitutes.
At V report each c in U(V) unless cleared by some MAIN data event or MAIN receipt z in V with ADOPT in
its named grant, c in vis(L⁺(z)), and either c absent from vis(L(z)) or z releasing its insert piece.
Return clearing IDs separately. A different grant held today or an unrelated approval clears nothing.

A changed client can still sign. Adopt an insert with two independent deletions of the same letter.
Two devices each undo one deletion. Neither alone shows it. Together they show it without clearance.
Report it on convergence. Undo and redo with ADOPT can clear it. This warning never changes admission.

### Interference warning

For each approval z in V set W = {o ∈ V | z ∉ L⁺(o)}. Compare MAIN at L(z), L⁺(z), W and W ∪ {z},
respectively old, shown, beside and after. Use [C1r](../../experiments/adoption-model/src/interference.rs)
with entries (parent,name), absent if unplaced. W is closed. Everything z adds already belongs to M(L⁺(z)).

- Split old → shown at common CharIds. Remove from beside IDs in shown but absent from old. Require each
  deleted run contiguous and ordered, or pure insertion neighbours adjacent including ends. Flag on failure or touch.
- Behind a hunk are the Inserts of gained IDs, all Deletes in M(L⁺(z)) targeting a removed ID even if masked
  or undone, and control items newly present there on that Doc relative to M(L(z)). A touch is an item or
  primary in M(W) outside M(L⁺(z)) deleting a gained ID or covering, listing or masking something behind
  the hunk. Count effective controls and primaries surviving Undo in after. Test targets regardless of masks.
- For a changed, present shown entry flag if beside changes the old entry or old chain from the new parent,
  or after lacks the shown entry. For other nodes flag differences between after and beside.
  Alarms may overreport duplicates or miss nearby changes. They never reject.

## 6. Constructing commands

[Commands S2](2-s2.md) govern all writers. Use one committed cut K and clock reading. Grow a trial by its own
earlier events only. Never copy primary ops. Never depend on the receiver's current view to interpret an event.

**Bases and writes.** For S2 §§2.1–2.5 take B (request) and C (current) on the **requested line**, both tree
and text. Resolve explicit heads by §3 before filtering. A fork must include its start. Use that line's positions,
overlaps, stale-base rule and live placements. Later MAIN edits, moves to Trash and renames do not conflict
on a fork until explicitly imported. Missing creator → NodeNotInBase. The same path never substitutes.
Ordinary edits retain S2 splitting and request settlement. Only control decisions acquire one signed boundary.

For controls choose targets from the selected base. Take every max_Pd of that view for each touched d as parents.
For a review step use its line at K plus earlier trial events. S2 undo and redo keep the exact supplied base.
Use S2 §2.3 for live placement before or after the **entire** step's tree effects. For each failed Doc report
TargetTrashed or TargetUnplaced in DocId order. A change of no visible effect still commits. An ordinary edit
checks C alone. Keep the Phase 3 folder exception on MAIN.

**Witnesses.** For a Version start with relevant replay heads (Doc and Tree for a Doc write). For an event
start with parents, the chosen grant, S2 witnesses, any needed Doc creator and previous receipt for a final restore.
Always include the fork creation on a fork. In ID order prove each required parent and creator present in the line view
of this closure. When absent add the least-ID incoming receipt in the selected version bringing that ID,
including MAIN receipts for following proposals. Receipt closure supplies the source and its dependencies.
Refuse if no witness. Emit max_L of the resulting set as the Version or, for a body,
auth_deps = max_L(evidence) minus ↓(all parents). Check the resulting cut still gives the requested heads
for a returned Version. {adopted insert} alone fails on MAIN. A fork's receipt may be its only head.

**Receipts.** Take all Repository heads at the trial cut just before r as parents. For proposal → MAIN
use F = max_L(X_s) at that same cut, including any new proposal decision.
For a chosen line snapshot take max_L of all its native data and incoming receipts, including creation,
plus MAIN's generators for a following proposal, at the **selected** version. This denotes the same view by §1.
Include F and the destination heads seen before transfer (Tree and each affected Doc, including adopted and
concurrent heads) in L through evidence or parents. For a start there is no destination yet. Never widen F.
Use S2 §6.2 governance heads for owner writes. Do not make root operations depend on review data just because
the store has it. A real dependency on v2 still requires v2.

**Plan.** One request intent. Each nonempty control step below is one event, ordered as §2. Steps do not
refer to items of their own event. A receipt is one separate event. Empty steps disappear.
Replace S2 §2.4's per-DAG output. undo.intent selects one key on every matching target of the supplied base.
redo.ops selects only the listed Undo addresses in that base, across any targets. Each command produces
one event. A second independent Undo survives. A signed Cancel can itself be targeted by a later Cancel.
One Cancel acts on its entire list. Restoring that item releases all its targets together. Receipts are never targets.

| Action | Steps in signing order |
|---|---|
| decline | On source b Mask selected native primary runs and Cancel selected other-author control items |
| take proposal into MAIN | One decline step also preserving MAIN refusals as below, then a receipt if any source data is pending |
| merge proposal into MAIN | On b Cancel all live b Masks absent from MAIN. Issue the pending receipt. On MAIN Cancel every b Mask effective after that receipt |
| restore | Freeze the live lines per selected refusal. Cancel the source list in one event, then the MAIN list in one event |
| undo adoption | On MAIN select distinct primary keys in new(r) of the given MAIN receipt |
| undo agent | On the selected MAIN or fork line select distinct primary keys by the named actor at the supplied cut, including declined and undone ones |
| start fork | One Fresh receipt fixing the selected source version. Return its ID as the new line |
| take selected history involving a fork | One receipt into MAIN or the chosen fork. No event if A adds nothing. Keep every control and original ID |

For proposal take into MAIN, include selected control targets and visit MAIN-declined b controls newest first by
(L-height,ID,index), adding a cancellation if still unrefused on b. Simulate the selected cancellations together
after each addition against the original cut. Only older controls can change. Add missing primary refusals,
coalesce ranges and check the full step. Refuse ReviewConflict for a required self-refusal or a selected or
previously MAIN-declined b piece left unrefused. Merge keeps hand edits, withdrawals and control refusals.
Cancelling Masks cannot activate another Mask, since they target no controls. Other blockers can remain.

For each refusal on a fixed fork test effectiveness independently at the source and on MAIN.
Cancel it wherever live, including **both** when live on both. A MAIN cancellation of “private” does
not restore the fork. A following proposal receives MAIN's cancellation automatically, so write there
only for a refusal live on the proposal alone. Show both results before signing. Require each step's grant.

A fork transfer brings the displayed snapshot whole. To take only part, first refuse the unwanted native
pieces on their own line and select the resulting version. Restore separately where needed.
If transfer to MAIN would remove an existing live refusal without a remaining refusal for that piece,
refuse ReviewConflict and require explicit restore on MAIN first. Show every foreign contribution.
For non-MAIN → existing fork, fail ReviewConflict for §3's missing MAIN prerequisite. Offer the required
MAIN version for separate review. This keeps an unrelated rename or move to Trash from riding along.
Following proposals receive MAIN automatically and have no direct import endpoint.

In both group undos expand each selected key on **every** target with a matching primary in the selected line view.
No keys in new(r) gives an empty plan. An unrelated actor with no matching primary gives EmptyUndo.
An earlier adoption of the same key is covered too. Concurrent extensions outside P survive. Neither command
cancels controls. Report surviving effective controls by the actor or in new(r) touching any primary outside actual
covers. Follow cancellation edges recursively to Undo covers and Mask ranges, including overlaps. Give both hide
and show where applicable, and the net effect by replay. For the [spike](adoption.md) the replacement yields
`ab22 → ab32 → ab3112 → ab3`. Equal-looking fresh characters are distinct. Show both originals before restoration.

**Before signing.** Use S2 §§1.3,2.6 per step for the bound key and actor. Check §§4–5 on the actual candidate
with each grant (pasts can differ). Among qualified live unexpired grants choose least ID among L-maximal ones.
Keep one grant across ordinary S2 edits. Plan the entire request before any signature. If any step fails, publish nothing.
At G9 return BaseNotRepresentable with exact required and allowed bytes, parent counts and affected targets.
Show “This undo needs N bytes. The limit is 1,048,576. Nothing changed.” Keep the selection and draft.
Offer explicit smaller **new** decisions with separate effects. Never truncate parents, drop a key or split the event.

## 7. One catalog, three adapters

Use [P6](2-p6-wire.md) deve.v1 with adoption.v2 in hello.required_capabilities and echoed capabilities.
An old host returns IncompatibleClient. Require negotiation before serving v2 data or commands. End old
sessions before the first v2 publication (IncompatibleClient, versions [1], close 1008, `adoption.v2 required`).
Keep v1-only calls and their recorded replies. Bind once to hello's repo and store instance, holding the lease
through queued work. Never resolve a ref in another store (ADR 0029).

Write H(V,b) for §6's line snapshot heads. J(V) is all native MAIN data and receipts to MAIN.
Then B(↓H(V,b),b) = B(V,b). Every generator of the right side lies below a selected head, including
all the incoming receipts. Conversely ↓H is contained in V. No foreign evidence alone is a generator.
List.version = max_L of all replay events and receipts. List.main = max_L(J(V)).
For a source b let review(V,b) = max_L(J(V) ∪ X_b(V) ∪ incoming receipts of b), including creation.
Compare.version is review(V,b) joined under max_L with H(V,destination) for an existing destination.
These cuts include unrelated MAIN approvals because they can settle disputes. A version is a set of event IDs.
Even a single-Doc version naming a Decision restores every group's past at that cut. History filters never narrow it.

| Method | Fields after Command for writes, entire params for reads | Result |
|---|---|---|
| proposal.list | at, page? | {version,main,rows,next?} |
| proposal.compare | source, destination, at, source_version?, page? | {version,source_version,base,rows,next?} |
| proposal.preview | method, corresponding fields except intent and Command, page? | {version,refusal?,required_bytes?,limit?,rows,next?} |
| proposal.take | source, destination, source_version, base, intent, refuse? | WriteAnswer |
| proposal.decline | source, base, intent, refuse | WriteAnswer |
| proposal.merge | source, base, intent | WriteAnswer |
| proposal.restore | source, base, intent, targets | WriteAnswer |
| undo.adoption | base, intent, receipt (OpId) | WriteAnswer |
| undo.agent | line, base, intent, target_author (ActorId) | WriteAnswer |

Use strict P6 JSON and flat Command. A line is a legacy BranchId string, `{"fork":OpId}` or `"fresh"`, in §2 order.
Use line wherever a branch is accepted, including alias, anchor, history and subscription. Fresh only as
a take destination, including its compare and preview. An address is `{"op":OpId,"index":u32}`. Use lowercase hex IDs, numeric u32,
decimal-string u64. Use S2 §1.4 digest in field order. For these new writes use method_version 1 with §2 lines,
base and source_version `set<OpId>`, intent IntentId, targets `set<Addr>` and refuse `list<(op:32,u32 from,u32 to)>`
in §2 order (JSON objects with those keys). Select replacement deletions and inserts independently.
For controls refuse whole items by index range. Expand refs before hashing.
`refuse` is required for decline and proposal → MAIN take (empty allowed on take). Omit it entirely,
including the count, on snapshot transfers. For S2 method_version 2 and exact bytes use the
[store and wire annex](adoption-store.md). Preserve S2 retry lookup. A legacy redo ID denotes index 0 of 04 only.

**Which base.** For decline, restore or merge compare to MAIN and use **compare.version** =
review(V,source). Merge takes a following proposal. For every take copy **compare.base** and
**compare.source_version**. For proposal → MAIN, base is review(V,source) and the source must be
current. Issue §6's native frontier. For all other takes base is H(V,destination), empty for Fresh.
In particular a fork → MAIN take uses H(V,MAIN), while restoring that fork uses the wider review cut.

Return source_version = H(V,source) unless given a pinned earlier source_version for a snapshot.
Resolve that input at or below V, require canonical H there and compare that source view.
MAIN is a valid source for forks. Never advance a pinned selection silently. Resolve both inputs
in one read. Continue at version with the same pinned input. For undo.adoption and undo.agent on MAIN
use list.main. For undo.agent on a fork use its current H, returned as the default source_version.
Apply §6's trial, placement and signing on that line. Reject changes to required current bases even
between preview pages.

**Pages.** List and compare are repository reads at P6 At. Before projection check admission of every
explicit head (S2 §5.6). A line read checks §3. Continue at the returned version. W23, kind 2 token, next
zero-based row ordinal u64. At most 256 rows, longest prefix fitting P6 budgets. Omit next at end.
List open MAIN disputes as [“dispute”,id,i] by piece, then one {source,pending,declined,disputed,unapproved}
per nonempty proposal and every fork in line order. Counts are u64 native pieces, last counts CharIds by
insertion line. Include merged and empty forks. A fork row adds started_from (its source line) once.

Compare emits arrays by tag in order below then tuple order, numbers by value and strings by UTF-8 bytes.
t is “repository”, “tree” or DocId, s is “main” or “source”. Use u32 indices. One row per tuple, no duplicates.
Include native pieces and, for a fork, its imported data labelled by origin. MAIN-native pieces have activity
but no proposal status. For transfers to another fork preview supplies destination differences.

- `["op",id,t,line,kind,author,signer,grant,intent,h]` per projection or Repository event including linked
  approvals, clearers and refusals. Kind is u8 tag, h is L-height u64. `["receipt",r,source,destination]` and
  `["head",r,head]` per frontier ID. `["piece",id,i,status,disputed,joint]` per non-MAIN piece, lowercase status.
- `["state",id,i,s,acts,undone]` when present (undone for controls means ineffective).
  `["link",id,i,role,other]` per main_refusal or source_refusal (Addr), approver or clearer (OpId).
  `["refused",r,id,i]` per declined piece in A(r) at L⁺(r) for MAIN receipts, even under Undo.
- `["insert",id,i,scalar]`, `["delete",id,i,insert,index,scalar]`, `["move",id,node,mode,parent,name]`
  (new_doc, new_dir or existing), `["undo",id,i,t,target_author,target_intent]`,
  `["cancel",id,i,t,addr]` per target or `["mask",id,i,t,op,from,to]`. Complete the cancellation graph with
  op and cancel rows for all other MAIN-view cancellers on the affected DAGs.
- `["text",doc,s,offset,insert,index,scalar]` per visible scalar and `["node",node,s,parent,name]` per placed
  side of differing entries. `["unapproved",insert,index]` for §5 reports, `["alarm",approval,t,node?]`
  for interference on relevant Docs or Tree, node only for Tree. Include the original author on lookup.

**Errors in order.** P6 decode (bad order InvalidParams, Order), limits and S2 §1.5 lookup before authorization.
Then HistoryDeletedHere, UnknownBase (including unknown selected heads), UnknownProposal or UnknownFork,
ReviewChanged on unequal current bases, InvalidSelection. Reject bad line pairs, a noncanonical selected H,
empty decline or restore, invalid ranges, refusal of one's own controls and targets outside the selected source.
Restore accepts only refusal addresses of native pieces live on at least one of the two lines (§6).
Require a MAIN receipt for undo.adoption and a non-root actor for undo.agent. No matching primary for the latter
gives EmptyUndo. For reads after V resolution check source and destination if present, then HistoryDeletedHere (−32000, empty
detail, keep connection). A write records that gap as a terminal rejection (S2 §1.5 row 8). Keep the draft.

Next §6 conflicts, then in build order TooManyChanges at event 10,001, S2 signing (ClockUnavailable, SigningRefused:Revoked/LeaseExpired/NoGrant),
G9 and B5 trial including holds. Count events, never items. Keep S2 exemptions. Finally check placements in (DocId,line) order for Docs receiving control items.
Keep S1 detail tags, 0000 for new codes. For oversized decisions extend 0011 with DAG 03 padded like Repository,
sum of group parent counts and exact required and limit bytes. Identify affected targets from the planned steps.
Zero events → 0001. Otherwise 0003 per touched DAG of controls or A(r), even when changed=false.
Compare before and after the plan by S2 §2.4 on destination (MAIN for proposal take/merge and undo.adoption, selected line for undo.agent).
For decline/restore OR per writing line. For Fresh compare with empty. Exclude wakeups.
Settle once under S1. A command receipt lists each body once. Set V′ = ↓(base ∪ built IDs), excluding wakes.
For review writes return next_base = H(V′,destination), including transfer receipts. For decline and restore
use H(V′,source), even if a restore also writes on MAIN. Refresh compare before another review.
Never pass the wider repository compare.version as an editing base on a fork. Fresh returns {creation ID}
even for an empty source. Other writes keep S2 §2.7 with whole event IDs. Retry reconstructs from the
original arguments and recorded IDs only, with no grant check, reselection, alias lookup or newer heads.
Retain RequestConflict, draft and journal recovery. P6 multipart above 2 MiB, RequestTooLarge over 16 MiB.

**Preview.** For all six writes repeat method, base and selection on every page. Use the bound author
(AuthorNotBound if absent). Bind token to normalized query including source_version and author.
Use base in place of At, accepting frontier or frontier_ref. Return it on every page. Decode, version and token
errors stay read errors. Run the same selection, ordering, conflicts, semantic replay and placement trial.
Do not choose a signing grant, sign, look up or store a request, settle or publish. Return the first deterministic
refusal with empty rows and no next. Otherwise omit refusal. Recheck the base on every page. No mixing snapshots or promise of signing success.
Keep reads within 2 MiB including continuation. If the selection cannot fit even with refs, retain it and report
RequestTooLarge. Only a person can choose a smaller independent action.

For each planned control compute §2 bytes with the correct envelope, including the fixed grant field,
omitting only the grant from the evidence computation. Refuse BaseNotRepresentable if even fixed fields,
items and mandatory parents exceed G9. Return that lower bound as required_bytes and G9 as limit.
Show provisional bytes and limit otherwise. A grant can subsume existing witnesses, so a provisional
excess alone cannot prove failure. Only the write knows the
final G9 size, clock, grant, D96.4 check on its exact past, signed IDs, dependent trial and capacity failures,
wrapper limits, request conflicts and settlement faults. A changed base also invalidates the plan.

Index logical events j from zero (u32). A planned event ID is j, a planned address [j,index], numbers first.
No new primary, character or Move tie-break depends on a planned ID. Use Fresh for the line created in this trial.
Emit the following groups in order, then tuple order as in compare.

- `["step",j,line,t,i,kind,…]` per item in wire order, repeating i per Cancel target. Use “undo” with actor
  and intent, “cancel” with address, “mask” with op and bounds. For a receipt use Repository, i=0,
  “receipt” and source, with `["head",j,id]` per selected snapshot head. For proposal → MAIN show max_L(X_s(K))
  and any planned source event. Only the write reduces these to F after adding grant evidence.
- `["size",j,bytes,limit]` per control event (u64). Snapshot heads equal F. Proposal heads name the same data as F.
- `["remains",addr,t,primary,direction,acts]` for §6 (compare primary row, “hide” or “show”).
  `["refusal",id,i,addr]` per live refusal of a brought piece just after MAIN receipt before final restoration.
  Compare with main_refusal to show renewals. Emit neither steps nor receipt rows for an empty plan.
- `["text",line,doc,side,offset,insert,index,scalar]` and `["node",line,side,node,parent,name]` from base
  to final trial on every affected writing line, including destination. Use “out” at old positions and “in”
  at new ones. Compare by CharId ignoring shifts of common IDs. Give each placed side of changed entries.

**Presentation.** CLI `deve proposal VERB`, `deve undo-adoption`, `deve undo-agent`, kebab-case flags,
`--preview`, `--refuse FILE`, targets `id:index` comma-separated, `fork:id` and `fresh`, P7 exits and JSON.
To redo only 乙 in the [first check](adoption.md#additional-checks-for-d178), use the Undo's ID with index 2.
To fork at an old version preview and take with destination fresh, then name the returned ID via existing
branch.alias.put. An alias is local. Failed naming leaves a usable ID. Take from MAIN into that ID to follow
selected work, or take from it into MAIN to give work back. Never use a name as identity.
Display a fork by local alias, else its latest anchor name by maximum (L-height,ID), else by source ID
and the creating record's local received UTC date (unknown when absent). Display only, never signed time.
CLI supplies intent and wrapper. Keep method and resolved arguments in the journal. Use explicit adopt, own_forks and
named fork IDs in grant commands. [MCP](4-mcp.md) maps dots to underscores, structured results and isError,
same fields without wrapper and intent, D150 held versions, derived IDs, retries and MAIN default.
Expose decline only on the configured source and other review writes in MAIN mode. Apply the same restrictions
to proposal_preview. No identity override. A local shell can still act as the person.

Before confirmation show the complete preview, original authors and approvals, compare's refusals and renewals,
declined originals before restoration, remaining controls, all open disputes, text and placement changes.
For a fork show source, pinned version, destination and inherited work. Withhold confirmation on refusal, missing
page, expired version or history gap. Restart on changed inputs. Only the host expands the plan. Explain an empty
undo.adoption as “This adoption only contains controls. There are no edits to undo.” Never claim success for
an empty selection. Refresh joint approvals, alarms and unapproved characters on reads and sync.

## 8. Partial knowledge

**Different versions.** Follow [authority](5-sync-authority.md) before [sync](5-sync.md) §7.
Never suppress Grants or Revocations. An unsupported root frame, even the first extended Grant,
can stop exchange before Hello. Abort that batch, keep earlier commits, upgrade and retry from proof.
Hello advertises supported versions. Compare unfiltered heads across all lines. Traverse every group's
parents and evidence through unsupported descendants. Send supported missing admissions dependency first
by (L-height,ID), one framed event once. Retry fragments by ID. No item can be requested as an independent op.
A receiving peer can see a prefix of a merge, never part of its control step. Report Plan.skippedVersions,
head gaps, state masks, queued work and incomplete sessions. Done attests transfer coverage only.

A v1 peer edits only its admitted v1 view and forwards only supported admissions. Unknown copies stop
the page and session at stage 2 without storage. A v1 child parks on a missing v2 input and fails stage 8
when all inputs admit. Never reinterpret a fork as MAIN or a following proposal. Keep originals, parked
work, drafts and outbox entries. D163 suspends delivery on lost membership until renewed. Show local
version and last contact or unknown. On upgrade reopen states, reconnect to every peer even on unchanged
heads, fetch missing supported ancestors (including B5 n5 below h3), wake, recompute and notify.
Do not re-sign outstanding requests. Catch-up needs a reachable holder.

**Local deletion.** [ADR 0028](../adr/0028-deleting-old-history.md), D166–168 and [5b](5b-cut.md) §§2–8 apply.
Apply C to **projections** on d, including native MAIN Decisions. Take whole groups, closed under P_d,
with native MAIN origins only. Every outside projection x on d has C ⊆ P_d⁺(x) and every item's reach
disjoint from C. Never cut Tree or Repository. In C each control reaches some native Undo cover there,
since Masks cannot target native MAIN. A later Cancel naming it therefore reaches C like a v1 Revert.
Check retained keys even for group undo. Obtain and verify an earlier start and suffix for every affected
Doc before acting. Otherwise park the whole received event or refuse a local write with HistoryDeletedHere.

Commit each start, projection marks and shared retention decision atomically. Discard that Doc's replay
rows only. Keep the exact frame, header, all addresses and facts needed by siblings until **all** projections
have passed their starts. A Tree sibling retains them indefinitely. A retained frame alone cannot justify
a Cancel across a cut. On request supply the entire original if held, identifying any missing past via 5b.
After last release keep the ID and boundary facts and answer with the 5b start and available suffix or
a history gap. Never emit a reduced frame. A start represents prior membership, never part of a version.

Keep 5b statements, grant ordering, pending and folder checks. Stop before any start required for a live
fork or a retained transfer's source view. For each such cut on d require either no data there or C contained
in its replay set, with enough facts to reproduce that exact view. Apply 5b §6 to names, listing gaps.
Retain §7 IDs, keys, boundary facts, ordered letters/authors/grants, tree, names and requests. Include
all cross-target and source references in boundary uses. For each boundary head or referenced removed y
keep the union of vis(L(z)) and vis(L⁺(z)) for z ∈ L⁺(y) as CharId ranges, also on late reference.
A removed event on another Doc can be the sole witness to earlier visibility. Carry the summaries with starts.
Keep clearance, approval and control facts of retained siblings too. A fully removed native event has
only MAIN projections with native pasts, so it cannot have introduced or released a non-MAIN letter.

If replay or judgment lacks evidence, fetch the earlier start, boundary facts and signed suffix and verify.
Interrupted delivery waits. For writes fetch first or refuse HistoryDeletedHere. Keep the whole draft.
Use 5b §4 for a missed device, preserving incompatible work and dependants with their copy and warning of
possible duplicates. No fabrication after all copies disappear. Transfer bytes still need 5b sign-off.

**For K.** An old proposal, even adopted, or an idle fork can still pin C at its base indefinitely.
A later 5b could retain receipt membership, refusal, identity and rights facts with adopted projections
inside C, or forget a fork locally and require verified recovery before reuse. Existing signed IDs,
origins and frontiers identify these inputs. No new signed field is indicated, but neither shortcut is allowed yet.

## 9. Store and cost

The [store and wire annex](adoption-store.md) specifies the schema-2 transaction, migration and encodings.
Keep one authority for original frames. Old binaries refuse SchemaUnsupported. Trial roots roll back.

Resolve anchors, subscriptions and history at the recorded cut. Cache by line, version and witnesses.
After durability publish one commit for all affected targets including review-only changes. Recompute
visible heads from union membership on transfer. Update following proposals for MAIN and fixed lines
only for their own writes and imports. Abbreviate and invalidate on overflow. Resnapshot before resuming.
Materialize only MAIN to the Markdown folder, preserving external divergences. A fork rename alone cannot
schedule a folder write. Export, backup, recorded replies and delivery use the annex.

**Indexed execution.** At admission share persistent radix maps by root. Merge equal nodes once per join.
Never copy ancestor sets per event or a dataset per fork. Keep line generators, membership, least receipt
witness and max_Pd heads, indexed by original ID and target. Join source roots according to §1.
Aggregate §4 edges only for **non-MAIN** controls that cross. Use all such source items on return to
MAIN and only newly entering ones for existing forks. Preserve origin, author and level across relays.

For each target and key at each P root store the max_P matching primaries and the OR of correction bits
over **all** matches, plus whether origins are empty, one line or mixed. Join by union and reduction of
maxima, OR even for subsumed heads, and union of origins truncated at mixed. Link each new primary or
Undo to the prior maxima of its key. Each matching predecessor is maximal or below a maximum. Thus a
MAIN Undo reads guarded with **one lookup** in the joined root. Follow links only for actual effects,
visiting each covered primary once per batch. Cancel folds direct item facts. Index effective blocker
counts, reverse Cancel edges, Mask endpoints and per-character deletion counts for incremental replay.

Maintain §5 seen ranges by union across L parents **and evidence**, adding vis(L(z)) and vis(L⁺(z)) at
each z. Include changes on joined cuts. Keep cleared ranges with clearing IDs by union plus §5's new
clearances. Share unchanged Docs. For first show probe affected CharIds against the seen root and
vis(L(o)) before adding o. Include every Doc group together. Tree changes alone cannot introduce a
text-visible ID. A previously hidden target with several deleting owners needs the final deletion count.

For each piece merge releases by union. Keep a single-approval candidate from either cut unless the other
contains its ID but omits it from candidates, precisely when a later refusal there excluded it. Merge maximal
decisions likewise (a later deciding approval excludes one). Extend an approval's **own past** first:
replace maxima where decided, empty singles on refusal and add eligible releases on keep. Then join concurrent
cuts. Index disputes, unapproved IDs, alarms and reverse links by affected target. Share equal ranges.

Charge f for heads, grant candidates and witnesses, d for targets, k for items, ranges and addresses,
a for affected edits, characters, placements and blocker edges, x for changed index nodes at joins,
approval links and wakes, y for output. Sum over actual trials. With indexed seeks among N rows budget
O(w log(2+N+w)) time and O(w) scratch records plus frames and cold kernel costs.

| Work | w and possible full scans |
|---|---|
| Admit or issue ordinary undo/redo | f+d+k+a+x. No history scan for a warm one-key edit. A key, propagation chain, join or wake can affect everything |
| Group undo | To ordinary undo add the actor prefix on that line or A(r) minus prior MAIN membership, then seek selected keys across targets. Either selection can span the repository |
| View | f + local changes + x + y. Cold replay reads the selected target's slots and links, never sibling text. One cold Doc can contain all text |
| Transfer, take, merge, restore | Add source membership and changed target work to f+d+k+a+x. A whole source or a reverse chain can span history |
| Preview | Same trial terms plus y, excluding grant search. No independent history walk |
| List and compare | Ordered lines, selected data, x and y. All lines or all pieces may appear. Cold alarms can require four cuts per approval, quadratic links or more work |
| Rebuild | All retained frames, starts and their indexed admission work |

Cold replay sweeps endpoints and links. For Tree keep balanced entry/exit sequences per component.
Compare ranks only within the same component to test cycles, then splice intervals in logarithmic time.
Spill queues, visited sets and sorted runs within D171. Stream one frame and one target at a time.
Verify on 512 MB, also exercise the 128 MB single-person goal. These are budgets pending measurements.

## 10. Work order after review

Paths start at crates/deve-*/src or apps/deve/src. Each part owns its named files and matching tests.
A owns shared types, exports, fixture IDs, shared wiring and acceptance registration (flows.toml with row-ids.txt).
Supply all method and message variants, including fork lines and item addresses, at A. Later parts provide
their test names and evidence to that owner. Proposed rows below close only on execution. No bytes freeze here.

| Part | Requires | Files and delivery | Checks and rows |
|---|---|---|---|
| A | D179 | model id, op, text, tree, alias, code, request/, wire/, json/, shared lib/mod and catalog. §2 types, §7 digest and paging shapes, §9 detail variants | Signed vectors, malformed order and size, old B5 and old retry bytes. Workspace (D86) |
| B | A | crdt graph, replay, undo, text/, tree/. Project one target with global ordinals, frozen coordinates and item activity | v1 and model differential, overlapping masks, hidden origins, skipped moves, one-item redo |
| C | B | ledger layout, wire, encode, decode, reject, error, rules, authz, check, state. Stage checks, scopes, whole dependency verdicts | §2 vectors, wrong DAG, missing group, co-signers, fork relay, every arrival order and D176 chains |
| D | B,C | ledger ledger.rs, store/ except cut/, views.rs, views/. Migrate, transact, index and deliver, export and restore | crash/rebuild, capacity, parked last parent, old binary, duplicate transfer, IPC ipc_review_reopen after G |
| E | D | core version, events, read/, cache, stream, folder/. Resolve line cuts, anchors, placements and subscriptions | cold/hot receipt-only refresh, no sibling load, no fork export to folder. IPC ipc_review_version and CLI cli_review_folder after adapters |
| F | E | core command/, engine, review.rs. One command trial for selection, pricing, preview, placement, receipt and retry | Independent replay below, old fork vs Trash, lost replies, grant failure. IPC ipc_review_retry and ipc_review_alert after G |
| G | F | protocol server/, client/, limits, parts, app host/ except sync/. Negotiate and paginate, enforce store binding | old clients, address order, stale pages, oversized events, cross-store refs. IPC ipc_review_pages and D–F rows |
| H | G | app cli/ except mcp/, journal/, entries/, snapshot/. Review, alias, take both ways and resume | --preview on all six, two stores and reopen after each [case due before K](adoption.md), CLI cli_review_spike and cli_review_folder |
| I | G | app cli/mcp/. Held versions and authors, proposal_preview and configured line checks | Same inputs and results as CLI, repeated calls and scope denial. MCP mcp_review_once and mcp_review_rights |
| J | H,I and Phase 5 gates | core sync/, protocol sync/, app host/sync/ | actual peers and restore. Existing sync_upgrade, sync_adoption, serve_backup at their own due items |
| K | J and signed 5b | ledger store/cut/ after D | older giver, interruption, missed peer. WS sync_review_cut |

Build A through G in order. C consumes B's tested replay. F consumes E's cut and read APIs.
H and I can run together in disjoint subtrees. A owns shared lib.rs and mod.rs files, including
store/mod.rs, cli/mod.rs and host/mod.rs, and shared registries throughout. Other owners supply their
part files and tests to those interfaces. D excludes store/cut/ entirely. J and K stay with Claude.
For F collect every page. Assert zero signatures, requests, journal or state changes. Execute at that base
and compare event boundaries, remaining controls, receipt-time refusals and deltas against independent replay
before wakeups. Match predictable refusals, empty plans, overlapping blockers, skipped moves and changed sources.
Use D77, per-row negative controls, durable rereads and independent cross-family review. Keep the two-store
gate separate from Phase 5 sync. No images (D160), new crates or product dependencies.

Update alongside implementation the ADRs 0018, 0024 decision 6 and 0028, architecture §§3–7, roadmap, document
and work maps, design/core and sync, S1/S2, P6 7a and wire, P7, folder publication, 4 and 4-mcp, 5 and
5-sync/authority, 5b-cut, guides and acceptance evidence. Leave ADR 0025 frozen.
