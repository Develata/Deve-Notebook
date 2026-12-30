# Adoption on a proposal branch · rules 2

**Status: signed for implementation (D177). The bytes are not frozen. An amendment for grouped controls and forks (D178) comes before part A of §10.**
[Gate and scenarios](adoption.md) · [D96](../research/2026-11-18-decision-log.md) · [C1r study](../research/2026-12-22-adoption-model/README.md).
Proofs are candidates pending independent review. Labelled model runs are finite evidence. §4 follows D176.

## 1. What a version means

Fix a pinned repository and finite admitted histories within capacity. Use [B5](1b-b5.md) with D36, [undo](1b-undo.md)
with empty horizon and the [kernels](1a-semantics.md). Keep [v1](../adr/0025-op-v1.md) frozen. Dispatch on **each body's own prefix**.

- `L(o)` is the strict past through parents and auth_deps. `P(o)` is the strict past through parents alone. Superscript + includes o.
  `↓S` is the union of L⁺ over S. A version V equals ↓V. `max_L` and `max_P` take the respective maximal elements.
  On longest paths L-height counts edges (S1), P-height vertices (tree Lamport).
- `X(V)` contains the Tree and Doc ops in V. Subscript b restricts by the op's **original** branch.
  Write 0 for MAIN and b ≠ 0 for a proposal. For a receipt r of source b define `A(r) = X_b(↓frontier(r))`.
- `M(V) = X₀(V) ∪ ⋃{A(r) | r is a receipt in V}`. The view at b is `B(V,b) = M(V) ∪ X_b(V)`.
  M(V) is the MAIN view. Restrict either view to one target for replay. Membership includes hidden ops.
  No receipt closes a branch or changes original branches. Governance has no branch view.
  An auth edge to a proposal op alone cannot add that op to M(V).
- A primary is an Insert, Delete or Move. Pieces are indexed from zero in Unicode scalar order for an Insert,
  in order of the targeted scalars visible at P(o) for a Delete o, and by 0 for a Move or control. A control is an Undo, Revert or Decline.
  A receipt is neither. Keys are `(author,intent)`, even across devices and branches. Only primaries can be undone.

**Closure.** For each o in either view let a = branch(o). By §3 the parents and any Doc creator belong to
`M(L(o)) ∪ X_a(L(o))`. Every requirement of foreign origin is already in M(L(o)) ⊆ M(V) since L(o) ⊆ V.
For native o the view includes all ops of the same original branch in V. For o adopted by r in V,
`L(o) ⊆ ↓frontier(r) ⊆ L(r) ⊆ V`, so every same-source requirement belongs to A(r).
Set union is idempotent and monotone in V. With no v2 op it gives B5 §B.3 exactly.

### Replay function on any such target set S

1. For an Undo u, `cover(u)` is every primary of the named key in P(u), across original branches, even if hidden or already undone.
   A control in S is effective iff no effective Revert in S lists it. This is well founded from newest to oldest.
   A primary is undone iff some effective Undo covers it. An effective Decline masks exactly its listed pieces.
   A primary piece acts iff present, not undone and under no mask. A control acts iff effective.
2. Compute each Insert's FugueMax position and each Delete's vector of targeted CharIds **once at P(o)**, recursively by smaller past.
   For scalar 0 the left origin is the preceding visible scalar or root. The right origin is the left origin's full successor
   including hidden nodes or end. Each later scalar is the preceding scalar's right child with scalar 0's right origin,
   even if a mask hides the preceding scalar in S.
   Keep every inserted node and the frozen sibling order. Emit a scalar iff its insert piece acts and no acting deletion target names it.
   Masking one of two acting deletes leaves the other. Hiding a parent never hides its children.
3. Replay acting Moves by increasing `(P-height,OpId)` computed before filtering. Apply the v1 self and ancestor tests at each step.
   A masked, undone or skipped creation still defines the node and its kind. A later move can place an unplaced node.
   Removing a move can enable a skipped one, even at a place no reviewer saw (D96).

**Algorithm and argument.** Mark adopted IDs once (§9), then walk each target in reverse P-topological order.
Mark every listed target of each effective Revert cancelled. Accumulate effective Undo covers and range endpoints of effective Declines.
Sweep sorted endpoints per primary. Apply all ends (−1) then starts (+1) at i before testing piece i. Count acting deletes per CharId.
Traverse the full FugueMax order once and replay the sorted moves once. A cancellation mark at visit time is exact by reverse induction.
Positive interval counts equal the union of masks, positive delete counts equal existential hiding.
Induction on P-height fixes origins and targets independent of final masks. Membership can grow while visible text shrinks.

## 2. Bytes

B5 §§A.1–A.6 and B.4 apply. Integers are unsigned, fixed width, big-endian. N means N raw bytes. MAIN is 16 zero bytes.
A set is a u32 count then strictly increasing unsigned lexicographic IDs.

```text
u16 rules | repo:32 | target | branch:16 | signer:32 | author:32 | grant | intent:16
set<32> parents | set<32> auth_deps | u8 tag | fields
target = 00 Repository / 01 Tree / 02 Doc followed by DocId:32
grant  = 00 absent / 01 followed by OpId:32
06 Decline         = u32 count | count × (op:32 | u32 from | u32 to)
13 AdoptionReceipt = source:16 | set<32> frontier
```

| Kind (tags in hex) | Target and branch | Body length with n parents plus auth_deps |
|---|---|---|
| 06 | Tree or Doc on b ≠ 0 | 177 + 32·[Doc] + 32n + 40 per range |
| 13 | Repository on MAIN | 193 + 32(n + frontier count) |

Both require Some(grant) and a non-root author. A receipt fits 32,761 IDs across parents, auth_deps and frontier,
counting repetitions between sets. One more would take 1,048,577 bytes.
Decline names exactly (op,i) with from ≤ i < to, ordered by raw op then numeric from. A Move requires [0,1).
In a v2 Grant `ADOPT = 0x0020` requires main=1. Allowed mask 0x003f. It implies no edit or undo right. Keep B5 enrolment.
Issue an explicit Grant for ADOPT. Its first occurrence already needs `0002`, even on v1 parents.
Writers emit 2 for either new kind, that bit or any direct v2 dependency, otherwise 1.
A v2 decoder accepts prefix 2 even for an unchanged v1 payload with only v1 dependencies, where writers emit 1 (D31).
Under 1, 06 gives `Malformed{payload}`, 13 `ReservedKind` and 0x0020 `Malformed{caps}`. Tags 20–22 stay reserved under both.

Frame `u32 body_len | body | signature:64`, body ≤1,048,576 bytes. OpId is SHA-256 of ASCII `deve-notebook.op-id`, one NUL, then body.
Sign ASCII `deve-notebook.op-sig`, one NUL, then body by B5 §A.5. Neither length nor signature enters the ID.
Fixed widths, count prefixes, strict order and complete consumption give a unique encoding, with maximal disjoint runs by §3 stage 3c.

### Connected vectors

Extend [B5 §F](1b-b5.md) R1, g1, g2, c0, t0, k1. Intent = ASCII row letter ×16. Only R has auth_deps.
The [test](../../experiments/adoption-model/tests/vectors.rs) prints IDs and two unframed bodies (join hex lines).

| Row | Inputs |
|---|---|
| G | v2 root Grant, parents g1,g2, D1, P alone (person “P”), MAIN only, ADOPT only, lease 0, no enrolment, label “review” |
| I | v1 K/A/g2 on B, Doc c0, parent k1, Insert(3,“甲🙂乙”) |
| D | D1/P/g1 on B, Doc c0, parent I, decline k1[0,1) and I[1,2) |
| R | D1/P/G, parent G, auth {D}, source B, frontier {D}. L(R) includes c0 and t0 through D. MAIN goes from `ab` to `ab甲乙` |

```text
G d0f1f3ab96d04d68a05a0fe25798b360c9ed8a5c60697f8ce90d8de65dc70882
I 06608c3fed8817726fc068bbdcc6bbad779b9c3d052e7e788a2a1ab5c4482b05
D 4cae22e9c3d8157a7729dbc975eff35fad90e78569297ca44f06ba4fe37a3f73 (321 bytes)
0002eaeef6fd567c6e27ad54d9418c2902375613c0042d02e349401936ad8f057b7902978ba57a1d
d07380ceed222116e47541eb75b83bb1c74173c6cb9bab06cc429d42424242424242424242424242
4242428139770ea87d175f56a35466c34c7ecccb8d8a91b4ee37a25df60f5b8fc9b3945000000000
0000000000000000000000000000000000000000000000000000000160ae65669adf69cac73e2b59
e3bc9230c5c2da64f6dc51b95e96ca231478f67e4444444444444444444444444444444400000001
06608c3fed8817726fc068bbdcc6bbad779b9c3d052e7e788a2a1ab5c4482b050000000006000000
0206608c3fed8817726fc068bbdcc6bbad779b9c3d052e7e788a2a1ab5c4482b0500000001000000
029fca2c8ec1eb3de9f3dd94e822f53458bb87a35bc5cbbd843722c43eddbe12ef00000000000000
01
R 1588a3abccffcbb5d0fc50a9dfe4cef66769de431e2a0192bf423e76fb3c7607 (289 bytes)
0002eaeef6fd567c6e27ad54d9418c2902375613c0042d02e349401936ad8f057b79000000000000
00000000000000000000008139770ea87d175f56a35466c34c7ecccb8d8a91b4ee37a25df60f5b8f
c9b394500000000000000000000000000000000000000000000000000000000000000001d0f1f3ab
96d04d68a05a0fe25798b360c9ed8a5c60697f8ce90d8de65dc70882525252525252525252525252
5252525200000001d0f1f3ab96d04d68a05a0fe25798b360c9ed8a5c60697f8ce90d8de65dc70882
000000014cae22e9c3d8157a7729dbc975eff35fad90e78569297ca44f06ba4fe37a3f7313424242
42424242424242424242424242000000014cae22e9c3d8157a7729dbc975eff35fad90e78569297c
a44f06ba4fe37a3f73
```

## 3. One admission order

Stop at first failure, left to right then top to bottom. Keep B5 §A.7 subchecks, names, outcomes and state × event table unless changed.
Here o is the candidate op, r for a receipt. Judge o against the admitted dependencies in L(o) once stage 7 passes.

| Stage | Facts and ordered failures |
|---|---|
| 1 | Frame alone. Missing length, remaining ≠ body_len + 64 in u64, or body_len < 2 → copy-refused `Malformed{framing}`. |
| 2 | Prefix and installed decoders. Zero → `Malformed{rules}`. Other unsupported → copy-refused `UnsupportedRules`. 1 takes frozen B5 through 12. |
| 3a | Body alone. Too large → `Malformed{size}`. Decode in wire order under §2. Bad field → `Malformed{field}`, except reserved tags → `ReservedKind` and non-increasing Revert targets → `InvalidRevert`. Leftovers → `Malformed{trailing}`. |
| 3b | Wrong target, grant option, author or branch for kind → `Malformed{combination}`. Overlapping dependency sets → `Malformed{deps}`. |
| 3c | B5 §A.7 step 3.5 per old kind, adding ADOPT without main at `Malformed{caps}`. Empty pieces, from ≥ to, overlap or touching within one op → `InvalidDecline`. Zero source → `InvalidSource`. Empty frontier of a receipt → `EmptyFrontier`. |
| 4 | Pinned descriptor. Different repo → `WrongRepository`. Grant to root → `Malformed{grantee}`. |
| 5 | Local record by OpId. Same retained signature → `duplicate:<state>`. Other signatures go to 6. |
| 6 | Frame and signer. B5 strict verification fails → copy-refused `BadSignature`. Verified duplicate → `duplicate:<state>`, keep first signature. |
| 7 | Direct dependency states, both sets. Any recorded rejection → `DependsOnRejected`. Else any held → hold `DependsOnHeld`. Else any absent or parked → park `MissingDependency`. |
| 8 | A direct dependency's prefix is greater → `RulesVersionRegression`. |
| 9a | Parents from another target → `WrongParentDag`. For Tree or Doc only, let S = B(L(o),branch(o)), with B(V,0) = M(V). Any parent outside S → `BranchViolation`. For Doc(d), d missing from S or other than New Doc → `UnknownDocument`. |
| 9b | Revert lists anything except controls in P(o) → `InvalidRevert`. Revocation references anything except a Grant in L(o) → `InvalidRevocation`. Anchor frontier F outside L(o) → `InvalidAnchor:NotInPast`, then `:NotAntichain` under L, then X head outside B(↓F,branch(o)) → `:NotVisible`. |
| 9c | Decline. Finish both checks for each range before the next in list order. Target missing from P(o), original branch different from o's or non-primary → `InvalidDeclineTarget`. Then to > piece count → `DeclineOutOfRange`. |
| 9d | Receipt of source b. Any frontier member outside X_b(L(r)) → `InvalidFrontier`. |
| 10 | B5 §B.4, L(o), pinned root and §4. `Unauthorized:` followed by first applicable reason in order RootOnly, RootCannotWrite, GrantNotInPast, NotAGrant, SignerMismatch, AuthorNotGranted, BranchNotGranted, CapabilityNotGranted, Revoked. |
| 11 | For Tree or Doc replay `B(L(o),branch(o)) ∩ P(o)` by §1, including adopted parents. B5 `OutOfRange`, `EmptyUndo`, `UnknownNode` (child first), `NotADirectory`. No further check for either new kind. |
| 12 | Local per-Doc event, inserted scalar and parent-link totals after addition must each be < 2³²−1. Count a Doc Decline as one event. Else hold `CapacityExceeded`. Otherwise admit. |

At 3a check count ≤ remaining/minimum width before allocation, B5 lengths and UTF-8, raw order **before** collection.
Fields `pieces` (including non-increasing (op,from)), `source` and `frontier` use their names in Malformed.
At 9, L follows both edge sets and P only parents. A Decline target via auth_deps alone fails. Redundant frontier ancestors are legal.

**Why judgment converges.** Copy refusals and stages 2–4 leave no new record. Retain all stage 7–12 outcomes with the verified frame.
Wake parked and held dependants from 7 on every dependency state change to quiescence (S1 §6).
A document hold still runs 7–10, then holds instead of entering 11. Only 12 starts that hold. Restart preserves it.
Assume common descriptor, supported versions, identical available bodies, at least one valid signature per stored ID and unique body per ID.
After 7, inputs through 11 depend only on signed past and pin. Concurrent revocations and later receipts cannot change them.
On the finite dependency DAG, induction gives the same stable result by stage 7 priority and these fixed checks, even with missing
leaves (possibly parked). Capacity and transient results are local. Collision or forged identity lies outside this argument.

## 4. Rights and inherited approval (D176)

For each non-root op o **one named Grant** in L(o) must suffice for branch(o), grantee = signer, author and capabilities.
Never pool rights. Only L(o) revocations count. Ignore clocks and labels. V3 levels are none < OWN < ANY (UNDO_OWN, UNDO_ANY).
`edge(a,c)` is level(c) if c.author=a and ANY otherwise. Compare ActorIds even under co-signing.
Throughout §§4–5, “on MAIN” for the origin of an op means branch 0. Membership in M(V) includes adopted proposal ops.

| Op | Required capabilities |
|---|---|
| Insert, Delete, Move, Anchor | B5 TEXT, TEXT, TREE, ANCHOR respectively |
| Decline | level ANY on the Decline's original proposal branch |
| Undo | level OWN if target_author = author, ANY otherwise. Add ADOPT on MAIN iff guarded |
| Revert | level = maximum edge(author,target). Add ADOPT on MAIN iff guarded |
| Receipt r | ADOPT on MAIN plus max edge(r.author,c) over **all** crossing controls c in A(r), even inactive or previously adopted. Empty max = none. No source scope required |

At stage 10 fix **guarded** from control c and P(c), independently of the grant. Every proposal control is guarded.
On MAIN an Undo u is guarded iff cover(u) contains a hand correction, a Revert iff **any** listed control is guarded.
An op o is a **hand correction** iff o originates on a proposal b and satisfies one of two tests.

- A Delete o targets at least one scalar whose Insert in P(o) has original branch b and an author different from o.author.
  An agent's Delete on b of only text inserted by a person on MAIN fails this test.
- A Move o has another Move of the same node in P(o) with original branch b and an author different from o.author.
  Count even a creation or a skipped, masked or undone Move.

A Revert listing only Declines is valid. A MAIN Revert restoring a Decline through any chain needs ANY and ADOPT
even when the Revert and Decline have the same author.

**Crossing.** For control c, foreign means an original branch different from c.branch. An Undo crosses iff cover(c)
contains a foreign primary. A Decline never crosses. A Revert crosses iff the list includes a foreign or crossing control.
Examples on b include cancelling a MAIN Undo of a b insert and cancelling another proposal's adopted Decline.
V1 reach stays the union of Undo covers, empty for Decline.

An approver may decide again on every piece of b. Both a Decline on b and a Revert of that Decline on b cost ANY
on b and ADOPT on MAIN to bring across, whether in one receipt or two. A receipt charges an extra MAIN undo level
only for effects crossing beyond b's pieces, where rights on b do not extend.
To prevent accidental restoration, `take` preserves MAIN refusals (§6) and comparison shows `main_refusal` and
the change from MAIN to proposal state (§7).

**Independence.** At any V, receipts, their adopted ops and guarded MAIN controls determine effectiveness of every guarded
control in M(V), §5 status of every proposal piece and whether each hand correction in M(V) is undone. Receipts fix proposal membership.
Every canceller of a guarded control is guarded, so reverse induction on the finite graph uses only those controls.
Every refusal is guarded, as is every Undo covering a hand correction. Other ops, however many or concurrent, cannot change
these answers with those facts fixed. Prefix 1 judgments stand. A proposal control in auth_deps alone cannot enter MAIN replay,
and stage 8 excludes receipts from L(o) for every admitted prefix 1 op o.

## 5. What a review says

Fix a version V and piece p of an op on proposal b. A refusal is a Decline naming p or, for a control,
a Revert on b listing p's op and written by a **different author** from that control's author.
A refusal is live in M(V) or B(V,b) iff present and effective in that particular view.

- `status(p,V)` is `pending` if p's op is absent from M(V), else `declined` if any refusal of p is live in M(V),
  else `adopted`. Return every live MAIN-view refusal and author. Report undone or ineffective and actual visibility separately.
  A control under a live refusal is ineffective. Withdrawing one's own primary changes activity without changing status.
  A Decline on b changes only B(V,b) until adopted. The same holds for a Revert on b of an adopted Decline.
- Approving ops are receipts and **all guarded MAIN controls**, including indirect Reverts. For each such z, keep means p acts
  in M(L⁺(z)), refuse means status(p,L⁺(z)) is declined. Dispute iff the L-maximal approving ops in V that keep or refuse p
  include both decisions, or p acts in M(V) and none of those maxima keeps it. An informed later approval can settle
  even a different piece's dispute. In scenario 4 opposite concurrent choices hide and flag both pieces. A guarded Revert
  above both choices cancelling both Declines restores both pieces and settles the dispute.
- Fix p. `hide(o)` iff o is an Undo covering p's op, a Decline naming p, or a Revert listing p's op or some t with show(t).
  `show(o)` iff o is a Revert listing some t with hide(t). Recurse into P(o) regardless of effectiveness.
  For any z, `new(z)` is A(z) minus M(L(z)) for a receipt and {z} otherwise. z releases p iff new(z) contains p's op or a show.
- For p acting in M(V) return the releasing approvals z in V that keep p and have no refusing approval y in V with z ∈ L(y).
  If empty, return **all** approvals in V releasing p, marked joint. At least an L-minimal adopting receipt releases p.
  Inactive pieces have no approvers. Keep (op,author,signer,grant) separately for originals and approvals. Label by G7.

### Deleted text (D96.4, engine only)

Undoing the agent's own deletion need not touch any signed refusal. D176 leaves this engine check outside admission.
Let `vis(V)` be CharIds inserted off MAIN and visible in the text replay of M(V) regardless of placement.
`U(V)` contains exactly the c in vis(V) targeted by a proposal Delete undone in M(V) at a slot unmasked in M(V)
(Insert and Delete branches may differ). Test every MAIN Undo or Revert o with

`U(L⁺(o)) ∖ (vis(L(o)) ∪ ⋃_{z ∈ L(o)} (vis(L(z)) ∪ vis(L⁺(z))))`.

If nonempty, **before signing** require ADOPT in the grant o names. This includes joined pasts. Never substitute parents or today's tip.
At V report each c in U(V) unless some z ∈ X₀(V) or receipt z ∈ V clears c. Clearance requires ADOPT in the Grant z names,
c ∈ vis(L⁺(z)) and either c ∉ vis(L(z)) or z releasing c's insert piece.
Return the clearing IDs separately. Owning another grant today or signing an unrelated approval clears nothing.

A changed client can still sign. Even with honest engines, adopt insert c and its deletion together, then undo the insert (w).
Concurrently undo the delete (u) and revert w (v), both based on w. Neither alone shows c. Together they show it without clearance.
Undo and redo with ADOPT can clear it. The [bounded runs](../../experiments/adoption-model/results/unapproved-text.md) illustrate both risks.

### Interference warning

For each approval z in V set `W = {o ∈ V | z ∉ L⁺(o)}`. Compare MAIN at L(z), L⁺(z), W and W ∪ {z}, respectively old, shown, beside and after.
Use [C1r](../../experiments/adoption-model/src/interference.rs) with entries (parent,name), absent if unplaced.

- Split old → shown at common CharIds. Remove from beside the IDs in shown but absent from old. Require each deleted run contiguous and ordered,
  or for pure insertion its neighbours adjacent (including ends). Flag that Doc on failure or a touch below.
- In that Doc take the Inserts of the hunk's inserted IDs, every Delete **present** in M(L⁺(z)) targeting a removed ID
  (even undone or masked), and the controls in M(L⁺(z)) ∖ M(L(z)). These are the ops behind the hunk.
  A touch is an op in `M(W) ∖ M(L⁺(z))` that deletes an inserted ID
  or covers, lists or masks an op behind the hunk. Count only controls effective in after and primaries
  not undone in after. Test targets regardless of their masks.
  Indeed W is L-closed and everything z adds to M(W) already belongs to M(L⁺(z)).
- For nodes with a changed, present shown entry, flag if beside changes the old entry or the old chain from the new parent,
  or after lacks the shown entry. For other nodes flag any difference between after and beside.
  Alarms may overreport duplicate approvals or miss nearby changes. They never reject.

## 6. Constructing commands

[Commands S2](2-s2.md) govern all writers. Use one writer cut K, growing the trial by its own preceding ops only.
Ordinary edits, undo and redo keep S2's bases, refusal order and common grant per command. Never copy primary ops.

- For X take **all** max_P heads on that target in the selected branch view. For a receipt r use the trial cut K
  immediately before r. Take all max_P Repository heads as parents and `frontier = max_L(X_b(K))`.
  Issue r exactly when the plan calls for a receipt and some X_b op is pending.
- The engine must put the frontier and the MAIN heads the approver saw into r's evidence. Include all max_P heads
  of M(K) separately for Tree (even unchanged) and each Doc targeted by A(r), including concurrent and adopted heads.
  They must all lie in L(r), even if reached indirectly. Repository parents cover all earlier receipts at K.
  Disputes, attribution and the interference warning read L(r).
- Add the chosen grant, creator, ordinary S2 witnesses and, for a final merge restore, the intervening receipt as applicable.
  For parents and creator in increasing ID order, if membership needs adoption and is still unproved below parents plus evidence,
  add the least-ID receipt adopting that op in the selected version. Write `auth_deps = max_L(evidence) ∖ ↓parents`.
  For each ordinary S2 Version take max_L of the replay heads **plus** witnesses chosen likewise (start with heads alone).
  Validate every explicit head in its own set's closure. Permit receipts as evidence. {adopted insert} alone fails on MAIN.
  For an explicit base recover its replay heads from that closure. Anchors follow §3.
- Keep S2 §6.2 governance heads for owner writes. Holding a receipt does not force a root op to name it.
  A root op actually depending on it requires v2. Following every receipt here would entangle pre-Hello authority with data.
- Apply S2 §§1.3,2.6 at one committed cut and clock reading. New commands select per op for the bound key and author.
  Check §§4–5 on the **actual unsigned candidate with each candidate grant** (pasts may differ). Exclude any missing bit.
  Among qualified, unrevoked, unexpired grants choose least ID of the L-maximal ones. For ordinary commands test all ops
  under one grant. Simulate before signing, including every take, merge or restore step. If any fails, emit nothing.

**Order.** One request intent. Within a step take Tree then increasing DocId. Per DAG write selected maximal Decline runs before
selected Revert targets, both in §2 order. Split these lists at the longest prefix fitting §2, recomputing dependencies after each.
If even one entry or an indivisible receipt cannot fit, return `BaseNotRepresentable`. Never shrink the base.

| Action at b | Entire plan, left to right |
|---|---|
| decline | On b sign Declines for selected primary ranges and Reverts for selected other-author controls. Stop without a receipt. |
| take | Apply decline, then preserve any MAIN refusals missing on b (below). Issue r if pending. |
| merge | Revert on b all b Declines effective in B(K,b) and absent from M(K). Issue r if pending. At the resulting trial cut K′ revert on MAIN every b Decline effective in M(K′). |
| restore | Revert exactly the listed live refusal IDs, entire targets, on b for those absent from MAIN, then on MAIN for those present. No receipt. |
| undo adoption | Undo on MAIN the distinct primary keys in new(r). No keys gives an empty plan (§7). |
| undo agent | Take every distinct primary key by the named actor in the supplied MAIN view, even declined and undone. Undo on MAIN. |

For take, visit MAIN-declined b controls by descending (L-height,ID). If no refusal is live on b, add a proposal Revert target,
updating effectiveness before visiting older controls. Batch those targets per DAG. Next sign missing primary refusals on b.
New cancellations affect only older controls. Fail `ReviewConflict` if that requires refusing one's own control or leaves
any selected or initially MAIN-declined b piece unrefused in B. After adoption M and B agree at that cut.
Merge leaves hand edits, withdrawals and control refusals alone (another author's redo is indistinguishable from a refusal).
After its receipt step every X_b op is on MAIN. Final cancellation removes every live b Decline and cannot activate
another (Declines target no controls). Other controls can still hide pieces.

For either group undo sort keys by the minimum (L-height,OpId) of their MAIN primaries, oldest first.
For each key undo once per DAG containing a primary of that key in M(K), using the entire selected MAIN base plus earlier steps.
An earlier partial adoption of the same key is undone too. A concurrent extension outside that base survives.
`undo.intent` and `redo.ops` keep S2 §2.4. Redo lists Undos only, adding ADOPT on MAIN if any listed Undo is guarded.
Another effective Undo survives. Neither control targets a receipt. Further Reverts can be signed entries.
**What remains.** Neither group command cancels controls. Take the effective MAIN controls in new(r) or by that actor in the
supplied MAIN view. Follow listed controls recursively to Undo covers and Decline ranges. Report each control with any
affected primary outside the plan's actual covers, including overlaps. For each such piece use §5 hide and show
for the direction of each control's effect (both can hold). Replay §1 separately for the net effect with all blockers.

[Model](../../experiments/adoption-model/results/scenarios.md). Refuse 11 of one intent 1122, replace the first kept 2 by 3,
merge and undo the agent. In `ab22 → ab32 → ab3112 → ab3`, 3 follows b before the hidden 1. Insertion alone keeps both 2s.
New IDs for 11 can yield `ab111122` after merge. Show both originals before restoring. Identical IDs occur at most once.

## 7. One catalog, three adapters

On [P6](2-p6-wire.md) `deve.v1` request `adoption.v2` in hello.required_capabilities for these methods and variants.
Echo in capabilities. Old hosts return `IncompatibleClient`. With v2 records require negotiation, else `IncompatibleClient`
(version detail [1], close 1008, `adoption.v2 required`). End old sessions before first v2 publication. Keep v1-only messages.
Bind once to hello's repo and store. Scope refs to that instance and hold its lease through queued work (ADR 0029).

Let `J(V)` be M(V) plus all receipts in V. List returns `max_L(X(V) ∪ J(V))`, compare for proposal b ≠ 0 `max_L(X_b(V) ∪ J(V))`,
list.main `max_L(J(V))`. The first four writes use compare's version, group undo uses list.main even with no proposals.
Preview takes exactly the corresponding write base. These cuts capture every
approval (even an unrelated one can settle a dispute). The cost is rechecking a review even after unrelated MAIN edits.

| Method | Fields after Command for writes, entire params for reads | Result |
|---|---|---|
| `proposal.list` | at, page? | {version,main,rows,next?}, main is the group undo Version |
| `proposal.compare` | source, at, page? | {version,rows,next?} |
| `proposal.preview` | method, that write's fields except intent and Command, page? | {version,refusal?,rows,next?} |
| `proposal.take` | source, base, intent, refuse | WriteAnswer |
| `proposal.decline` | source, base, intent, refuse | WriteAnswer |
| `proposal.merge` | source, base, intent | WriteAnswer |
| `proposal.restore` | source, base, intent, targets | WriteAnswer |
| `undo.adoption` | base, intent, receipt (OpId) | WriteAnswer |
| `undo.agent` | base, intent, target_author (ActorId) | WriteAnswer |

P6 At, Token, Version and flat Command apply. Encode writes per S2 §1.4 in table order, method_version 1, source BranchId, intent IntentId,
base and targets `set<OpId>`, refuse `list<{op:OpId,from:u32,to:u32}>` as in §2 (also [0,1) for a control).
Take the complement subject to §6. Select replacement targets and new scalars independently. Expand refs before hashing.
Use strict P6 JSON, lowercase hex IDs, numeric u32 and decimal-string u64.

**Pages.** List and compare are repository reads. Take V at tip, frontier/ref or repository anchor.
At an explicit frontier check admission of all heads before projecting to the requested view (S2 §5.6 as for anchor.list).
Branch reads still check visibility. Continue list and compare with the returned frontier/ref.
For all three reads use W23 read checks, kind 2 token, next zero-based row ordinal u64.
Send up to 256 rows, longest prefix fitting P6 budgets. Omit next at end.
List open MAIN disputes first, one `["dispute",id,i]` per piece in (OpId,index) order, so group undo can show them
without opening any proposal. Then one `{source,pending,declined,disputed,unapproved}` per nonempty X_b, b ≠ 0 in ID order. Counts are u64 pieces,
last counts reported CharIds by insert branch. Include fully merged branches.

Compare for proposal b emits arrays by tag in order of first mention below, then tuple order (numbers by value, strings by UTF-8 bytes).
Use t = "repository", "tree" or DocId, s = "main" or "proposal", indices and offsets u32. Sets produce one row per member.

- `["op",id,t,branch,kind,author,signer,grant,intent,h]` per X_b op, source receipt and linked refusal, approval or clearer.
  kind = u8 tag, h = L-height u64. For each receipt r of b give `["receipt",r,head]` per frontier member.
  `["piece",id,i,status,disputed,joint]` per source piece (§5 lowercase, flags bool, joint false without approvers).
- `["state",id,i,s,acts,undone]` when in that view (undone for controls means ineffective).
  `["link",id,i,role,other]` per main_refusal (live in M(V)), proposal_refusal (live in B(V,b)), approver and clearer,
  other their OpId. Include indirect releasing approvals (§5).
  For each source receipt r, emit `["refused",r,id,i]` for every source piece declined at L⁺(r), even under Undo.
- Per source piece give one `["insert",id,i,scalar]`, `["delete",id,i,insert,index,scalar]`, `["move",id,node,mode,parent,name]`
  or `["undo",id,target_author,target_intent]`, and per target of Revert or range of Decline respectively
  `["revert",id,target]` or `["decline",id,op,from,to]`. One scalar per scalar field. mode = new_doc, new_dir or existing.
  For new_doc, node is the DocId. Complete the cancellation graph with revert and op rows for every other Revert
  in M(V) on a DAG touched by X_b.
- For each source Doc in each view give visible `["text",doc,s,offset,insert,index,scalar]` and for differing placements
  `["node",node,s,parent,name]` per placed side. Give `["unapproved",insert,index]` for reported MAIN CharIds inserted on b,
  and `["alarm",approval,t,node?]` for §5 on source Docs and tree, node only for Tree. No duplicate rows.

Under adoption.v2, `history.list` adds HistoryPayload `{"decline":{"pieces":[{"op":…,"from":…,"to":…}]}}`.
Use §2 order and bounds, OpId and two u32s. Slice pieces as P6 field 2 by range ordinal.

**Write refusals in order.** P6 decode (bad list order `InvalidParams`, Order), limits, S2 §1.5 including lookup before authorization.
Then unavailable history (`HistoryDeletedHere`, §8), unadmitted base head (`UnknownBase`), zero or absent source (`UnknownProposal`),
base unequal to the current appropriate head set (`ReviewChanged`, compare afresh), bad selection (`InvalidSelection`).
Check range shape and bounds against X_b, excluding the caller's controls. Require nonempty decline or restore.
Restore accepts only IDs of refusals on b of b pieces. At the base each listed refusal must be live
in M(V) if present in M(V), otherwise in B(V,b). Require a receipt for undo adoption and a non-root actor for undo agent.
No primaries for undo agent gives `EmptyUndo`. On a write, `HistoryDeletedHere` is a recorded terminal command rejection
under S2 §1.5 row 8. Retain the draft and use a fresh request after recovery. For list and compare, after V resolution
check `UnknownProposal` (compare only, zero or absent source) then `HistoryDeletedHere` (P6 −32000, empty detail, connection unchanged).

Check §6 conflicts, then in build order refuse op 10,001 (`TooManyChanges`), check S2 signing including §5
(`ClockUnavailable`, `SigningRefused:Revoked/LeaseExpired/NoGrant`), G9 and B5 trial including holds. Finally apply S2 §2.3
in (DocId,branch) order. Each Doc control needs live placement before or after on its writing branch (`TargetTrashed` or `TargetUnplaced`).
Settle atomically under S1. Retain drafts, `RequestConflict`, transient errors and durable replay under S2 §1.5.
Keep S1 error details, 0x0000 for new codes. On success 0x0001 for no ops, else 0x0003 for DAGs of controls or A(r).
A take writing only r returns 0x0003 for every DAG touched by A(r), even if no visible effect changes.
Compare pre/post per §2.4 on MAIN for take/merge/group undo and OR over writing branches per DAG for decline/restore.
Return max_L(base ∪ built IDs) via next_base even on retry. Exclude wakeups. A peer may see a prefix.
P6 multipart over 2 MiB, `RequestTooLarge` over 16 MiB. Keep table method in the CLI journal with target absent,
input the lowercase hex of source, receipt or target_author respectively. Apply S2's same-action recovery before a fresh write.

**Preview.** Send the dotted method of one of the six writes above and its remaining fields flat, including base,
omitting intent and the command wrapper. Use the bound author (`AuthorNotBound` if absent). At that base run the write's §6 trial:
same selection, ordered plan, conflicts, §1 replay and placement checks. Stop before needing a signing grant.
No signature, request lookup or record, journal entry, settlement or publication. A write always checks again.

Use base in place of At for W23 and return its Version on every page. Repeat the same fields with page = next.
Bind the token to the query including method, selection and base, and to the same author (append ActorId to the query input).
Decode, version resolution and token errors stay read errors. For a resolved base, return the first write refusal code
determinable by this trial in the order above as `refusal`, with empty rows and no next. Otherwise omit refusal.
Check for `ReviewChanged` even mid-listing. Never mix cuts or promise signing will pass.
A preview names its base as P6 At does, by frontier or by frontier_ref, so the base never outgrows the 2 MiB of a read.
If `refuse` or `targets` does, with room for a continuation, the client does not send it. The person first refuses
a part with `proposal.decline`, which writes no receipt, or restores in parts. No read needs multipart.

Number logical steps j from zero (u32), before §6 splits lists into signed bodies. Refer to a planned control by j
instead of inventing an OpId. Splits, IDs and checks depending on the chosen grant belong to the write.
Only controls and a receipt can be added, so no new primary key, CharId or Move tie-break depends on those IDs.
Emit only these groups in order, within each by tuple after the tag as for compare:

- `["step",j,s,t,kind,…]` in plan order. One step per DAG and action in each §6 pass.
  Use `"decline",op,from,to` per range, `"revert",target` per target, `"undo",target_author,target_intent` per key
  (one step per key and DAG), or `"receipt",source` once on MAIN, t = "repository". An empty plan has no steps.
- `["remains",control,t,primary,direction,acts]` for §6's remaining controls on MAIN. Use compare's insert, delete or
  move row as primary so the affected piece can be read even if it stays hidden. Give one row per direction "hide"
  or "show", with the piece's actual post-plan activity even under overlapping controls.
- `["refusal",id,i,control]` per live refusal of a b piece on MAIN immediately after the receipt, before any final restore,
  even under Undo. Control is an existing OpId or j (numbers first). The receipt renews the decision for a piece
  already declined on MAIN and brings a refusal otherwise. Compare control with main_refusal to see whether the
  previous refusal survives or needs replacement. No receipt gives no such rows.
- `["text",s,doc,side,offset,insert,index,scalar]` and `["node",s,side,node,parent,name]` for differences from base
  to the final trial on every touched Doc and the tree. Use MAIN and, if the plan writes on b, B(·,b) too.
  Use side "out" for losses at old scalar offsets and "in" for gains at new ones. Compare by CharId (insert,index),
  ignoring shifts of common IDs. For each changed placement give the old and new entries on their respective sides,
  omitting an absent side. A change of name or parent gives both rows.

**Presentation.** `deve proposal VERB`, `deve undo-adoption` and `deve undo-agent` use kebab-case flags, [P7](2-p7.md) versions,
IDs, exits 0/1/2/3 and `--json` codes. CLI supplies intent and wrapper. Use JSON `--refuse FILE`, comma-separated targets and explicit `adopt` in `deve grant --caps`.
[MCP](4-mcp.md) replaces dots with underscores. Same fields minus wrapper and intent, D150 held versions, derived IDs, retries,
structured results and isError. Expose decline for the configured proposal and other new writes in MAIN mode only. No identity override.
Keep D150's MAIN default. A shell can still act as the person. Default `at` to tip, expose next as page and dereference Version for base.

Each of the six commands takes `--preview`. MCP adds one read `proposal_preview` with the same fields as the wire read.
Both use the corresponding write's branch restrictions. Preview alone creates no intent or request ID.
Before a person or agent confirms any of the six writes, show the complete preview for that author, selection and base.
Withhold confirmation on refusal, missing page, expired version or history gap. Restart review on changed input.
Use list's dispute prefix at that base for all open disputes. For proposal decisions show compare(b)'s main_refusal,
proposal_refusal and state changes alongside the receipt's refusals and renewals. Show declined originals before restoration,
remaining controls, text and placement changes. Only the host expands the selection and replays the plan.
For an empty adoption plan say “This adoption holds only undos and refusals, nothing was typed that could be taken back.”
Do not present a no-op as a successful undo. Keep the wire answer above.
On MAIN reads and sync refresh use list and compare on affected proposals for joint approvals, alarms and unapproved CharIds. Keep refused input.

## 8. Partial knowledge

**Different versions.** Follow [authority](5-sync-authority.md) before [sync](5-sync.md) §7. Never suppress a Grant or Revocation.
An unsupported root frame (even the first ADOPT grant) can stop exchange before Hello. Abort that batch, keep earlier commits, upgrade and retry from proof.
If authority succeeds, Hello advertises supported versions. Compare unfiltered heads across all branches, walk both edge kinds
through unsupported descendants, then send supported missing admissions dependency first by (L-height,ID).
Plan.skippedVersions, head gaps, state masks, queued work and incomplete sessions mean report partial progress.
Done attests transfer coverage only. Never label that text synchronized while a gap remains.

A v1 peer displays and can edit only its admitted v1 view. It forwards only supported admissions. An unknown copy stops the page
and session at stage 2 without storage. A v1 child parks on a missing v2 input, then fails stage 8 once all inputs admit.
Keep known originals, parked work, drafts and remote outbox entries. D163 suspends delivery on lost membership until renewed.
On upgrade reopen recorded states, reconnect to **every** peer even on unchanged heads, fetch missing supported ancestors
(including B5 n5 below h3), wake, recompute and notify. Never re-sign an outstanding request to upgrade it.
With equal available admissions §1 gives equal views. Catch-up needs a reachable holder. Offline ignorance and old software
cannot be detected remotely in general. Show the local version and last contact or unknown until compared.

**Local deletion.** [ADR 0028](../adr/0028-deleting-old-history.md), D166–168 and [5b](5b-cut.md) §§2–8 replace the horizon.
No global expiry, frozen pair or no-op Decline. A safe start C in d contains **native MAIN** text only, is parent-closed,
and every other text op o in d has C ⊆ P⁺(o) and reach(o) disjoint from C. Apply the remaining statement, folder,
pending, name and permission gates unchanged. Declines can name only proposal primaries, already excluded from C.
Even adopted, declined or withdrawn proposal ops therefore pin their own history and every suffix needed for review.
No surviving control can list one in C. Every control there ends at a nonempty native Undo cover in C, contradicting
reach disjointness. Thus guarded bits rebuild on the suffix. Check group undo against retained intent keys too.

Keep 5b §7's IDs, intents, boundary facts, ordered letters/authors/grants, tree, names and requests, plus receipts,
source frames and suffix controls. Include cross-DAG references among boundary uses.
Preserve also, for each boundary head or referenced deleted op y, the union of vis(L(z)) and vis(L⁺(z)) over z in L⁺(y)
as ranges of proposal CharIds. In §5 let j of another Doc depend on u,v and let h undo the insert after v alone.
Child k of j also depends on h. Only j saw c. After deletion through k, Revert of h knowing k needs this fact.
An op in C cannot clear c, since no proposal precedes it in its Doc and it changes no other Doc. Carry the summary with starts,
also on late reference. Trust below a start is 5b's with its letter check. Transfer bytes still need 5b sign-off.

If replay or judgment lacks evidence, obtain the giver's earlier start, boundary facts and signed suffix, verify and retry.
Interrupted delivery waits without rejection. Before a local write fetch first or refuse `HistoryDeletedHere`, preserving the draft.
Show the gap at affected names. Apply §4 of 5b for a device missed by deletion, setting aside incompatible edits and dependants
with their old copy and warning of possible duplicates on re-entry. No fabrication or undelete guarantee after every copy is gone.

## 9. Store and cost

[S1](2-s1.md) OpRecord already has rules, kind, branch and target. Keep frames, states, dag_log, waiting, requests,
request_chunks and raw sync heads. Index Decline in control_levels at ANY. Add these **derived** indexes atomically
with admission (keys in order, S1 widths). No new primary column or duplicated log.

| Index | Value |
|---|---|
| source(branch,L-height,id) over non-MAIN X | target |
| facts(id) | immutable lengths, hand-correction bit, reach branches (empty, one, mixed), §4 guarded and crossing bits, replay references |
| projection(id) | shared roots for the summaries below at L⁺(id), and separately for P⁺(id) |
| review(branch) | current root and §7 list counts, with piece links ordered by role and ID |

On enabling v2 take the exclusive store lock, verify pin and schema, rebuild from schema 1 by causal S1 replay,
then atomically publish schema 2, fresh tables and delivery generation. Keep bodies, verdicts and v1 requests unchanged.
On crash see old or complete new. Old binaries refuse `SchemaUnsupported`. Rebuild identically from primary rows and any 5b starts.
Rollback discards trial roots. After durability publish all affected views, review-only changes and folder exports once.
Key caches by witness too. Open delivery at the recorded cut with exact max_P of B per DAG and §6 witnesses.
P6 part 7a's raw branch pair shortcut fails once paths leave and re-enter b. Between receipts remove parents and add each visible admission.
For a receipt or unrepresentable delta use S2 abbreviated delivery and `CursorInvalid:Evicted` to force a fresh snapshot.
Expose history.list on the projected set in S2 order (§7). Compare exposes the receipt links.

**Implementation bound.** Use persistent radix maps on fixed-width keys. Share equal subtrees and merge each distinct input root once.
Index X by branch under L, MAIN membership with least adopting witness and per-target heads. For each target and key
under P store the **set** of max_P matching primary IDs and the OR of hand-correction bits over **all** matching primaries.
At a join union and reduce the head sets. OR the bits even for subsumed heads. Extend with each matching primary.
Thus a MAIN Undo u reads guarded from the target key's bit at P(u) in one lookup, even if no head is a correction.
Union frontier source projections for A. Combine reach branches by union truncated at mixed and fold §4 bits over direct targets. Maintain §5's
seen and cleared ranges by union, adding each op's before/after observations and clearers. For each primary and Undo
link to max_P earlier primaries of its own or targeted key in P. From effective Undos mark once per reached primary.
Every matching predecessor is maximal or below one, so induction recovers the covers' union without repeated scans.

Keep §7 head sets, open disputes and reported CharIds ordered in the shared roots. Index MAIN ops as in S1 intents
by (author,intent,DAG,id), including adopted ops. For undo agent scan that author prefix, including controls.
For undo adoption enumerate A(r), subtract by membership in M(L(r)), then seek each selected key across DAGs.
Include §8's retained key checks. Read the first-show ranges only for the control's Doc: every other Doc's visible
IDs after o were already visible at L(o), which §5 subtracts. A Tree control cannot first show text under §5.
Index Reverts by DAG and alarms by affected target so compare need not scan other histories.

For deep trees keep entry/exit markers in a balanced sequence with subtree sizes, parent links and stable handles.
Give each unplaced node its own component initially. Skip iff child and destination share a sequence root
and the destination's entry lies in the child's closed interval. Compare ranks only within one component.
Otherwise splice that interval before the destination's exit. This preserves exactly the nested subtree intervals,
so rank and split/join implement both cycle checks and moves in O(log(2+nodes)) time per Move, linear space.

For each piece merge releasing IDs by union. For eligible single approvals keep a candidate from one cut unless it is in
the other cut and absent from its candidates. Precisely then a later refusal there excluded it. Apply the same operation to
maximal decisions (a later decision excludes it). At an approval replace maxima for decided pieces, empty singles on refusal
and add eligible releases on keep. That step extends the approval's own past L(z) alone. A cut that already holds concurrent
approvals joins L⁺(z) by the rule above: replacing or emptying its sets would drop approvals that z never saw.
This proves the incremental rules by union and single-op extension. Share equal runs.
Use indexed membership and a linear merge on common CharIds for hunks, reverse links to accumulate touches.

Count n source ops, scalar slots and edges, f relevant heads and grant candidates, q listed branches, k selected ranges or controls,
a affected primaries/targets and y output rows. Charge x for projected links, index differences visited at joins, witnesses,
approvals, alarms and wakes summed across trial steps. With fixed-width keys and the indexes above budget O(N log(2+N)) time,
O(N) scratch entries and at most O(N log(2+N)) new map nodes, plus S1 disk probes and kernel costs below.

| Operation | N |
|---|---|
| list / compare | q + f + y + x / n + f + y + x |
| validate or sign Decline / Revert | k + f + a + x |
| receipt, take, merge, restore | n + f + k + a + x |
| undo, redo, first-show check | f + k + a + x for the selected keys or targets, plus n for the receipt source or actor prefix in group undo |
| proposal.preview | corresponding write trial, plus y for its rows. No additional history walk |
| replay a prepared view | n + a + x, plus its output |

A prepared cut of n slots and e links needs one traversal and endpoint sort, O((n+e) log(2+n+e)), even for overlapping masks.
No bound solely by proposal bytes is possible. One Undo can span an intent, one Move can invalidate a whole suffix,
and n concurrent approvals of n pieces alone give Ω(n²) links. Charge text walks by records advanced/retreated (W2), tree suffix
as above, cold loads by touched DAGs and each distinct alarm comparison by its affected slice. Rebuild adds a retained ledger pass.
Charge all heads in the supplied base, even unrelated MAIN heads, and D150's grant scan on agent writes.
An approval can settle unrelated disputes. Charge the changed review links in x even outside the proposal.
Page results and spill sorted runs within the shared device budget (D104, D171). Seek by ordinal in the ordered
result of one trial. Reuse it only for identical inputs, rechecking the base and history availability. On eviction charge a fresh trial.
No per-proposal replica.

## 10. Landing plan after review and signature

Paths start in `crates/deve-*/src` or `apps/deve/src`. A alone freezes ports and owns shared exports, fixtures and matrix edits
(flows.toml and row-ids.txt together). Others own their files and same-part tests. New rows are proposed. None closes here.

| Part | Waits | Files | Tests and rows to close |
|---|---|---|---|
| A | signature | model op, text, tree, code, request, wire, shared mod/lib declarations | §2 and request vectors, unchanged B5, corrupt order. Workspace only (D86) |
| B | A | crdt undo, text/, tree/ | differential v1/C1r, overlapping ranges, hidden origins, skipped moves. Workspace |
| C | A | ledger layout, encode, decode, error, rules, authz, check, state | malformed pairs, all delivery orders, co-signers, guarded chains, crossing receipts, ordinary redo. Workspace |
| D | B,C | ledger ledger.rs, store/, views.rs, views/ | migrate, kill, rebuild and hold. IPC `ipc_review_reopen` after G |
| E | D | core version, read/, cache, stream, folder/ | receipt-only refresh, anchors and saved files. IPC `ipc_review_version`, CLI `cli_review_folder` after adapters |
| F | D | core command/, engine, review.rs including preview from the command trial | oracle vs incremental, preview checks below, guarded redo and grant failure, stale and lost replies, fork alert. IPC `ipc_review_retry`, `ipc_review_alert` after G |
| G | A then E,F | protocol server/, client/, app host/ except sync/ | old clients, paging, cross-store isolation, changed query, stale base between pages, split control lists and overlapping receipts. IPC `ipc_review_pages` and D–F IPC rows |
| H | G | app cli/ except mcp/, journal/, entries/ | `--preview` on all six, two independent stores, every [spike 4 step and five additions](adoption.md), reopened after each. `cli_review_spike`, `cli_review_folder` |
| I | G | app cli/mcp/ | `proposal_preview` parity, identical calls, branch grant denial. `mcp_review_once`, `mcp_review_rights` |
| J | H,I and Phase 5 gates | protocol sync/, app host/sync/ | actual peers and restore. Existing `sync_upgrade`, `sync_adoption`, `serve_backup` at their own due items |
| K | J and signed 5b | ledger store/cut/ after D | older giver, interruption, missed peer. WS `sync_review_cut` |

**F, each write.** Gather all preview pages. Assert no signing, request or store change. Execute at that base and
compare steps (fold split bodies), remaining controls, receipt-time refusals and both views' deltas against independent
replay of the committed ops before wakeups. Match predictable refusals too. Cover empty adoption, no proposals,
renewal, overlapping blockers, cross-Doc keys and skipped Moves. Fail on an unrelated Doc load or a missing delta.

Use D77, per-row negative controls, durable rereads and cross-family data review (D149). Keep the two-store gate separate from Phase 5 sync. No images (D160), new crates or dependencies.

**Documents owed with implementation.** New rules ADR and index (keep 0025 frozen), 0018, 0024 decision 6, 0028 boundary facts,
architecture §§3–7, roadmap, document and work maps, adoption status, design/core and sync, S1/S2, P6 part 7a and wire, P7, folder publication,
4 and 4-mcp, 5 and 5-sync/authority, 5b-cut, guides for agents, grants, review, recovery and client upgrades, and acceptance evidence.
