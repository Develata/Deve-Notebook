# Partial adoption: what an executable model says about six designs

Status: **a recommendation for the owner, not a decision and not a spec.** Written by Claude on 2026-12-22 for steps 1 and 2 of [`docs/work/adoption.md`](../../work/adoption.md). The model is [`experiments/adoption-model`](../../../experiments/adoption-model/). Its [`DESIGN.md`](../../../experiments/adoption-model/DESIGN.md) defines the terms, properties (P1 to P9) and commands used here; its §8 lists every change to a definition. That note was reviewed twice: [r1](design-review-agy-r1.md), [r2](design-review-agy-r2.md). No one has reviewed the results yet.

*Run* means exhaustive within the bounds below. *Derived* means argued, not run.

## Recommendation

Take **`C1ru`**: a new op `Decline` that refuses character ranges, a receipt that names a frontier, and a rule that proposal text nobody approved reaches `MAIN` only with `ADOPT`.

- It keeps the proposal's own ops, so authors, order and undo stay as in v1. Text appears twice only if the agent proposes it twice.
- In the default tiers (86,449 histories) it fails one property, because it follows the owner's rule for stale edits.
- In the release tiers (19.7 million histories) it has the limits listed below. C1r, the same design without the rule, has all of them too, and shows unapproved text in 29,672 histories.

## What the format gains

One capability, two payload kinds, one admission rule. No v1 op changes.

| | `Decline` (new kind) | `AdoptionReceipt` (`0x13`, reserved) |
|---|---|---|
| Fields | `pieces: set<{op: OpId, from: u32, to: u32}>` | `source: BranchId`, `frontier: set<OpId>`, `reviewed: set<OpId>` |
| Envelope | target `Doc` or `Tree`, on the proposal's branch | target `Repository`, on `MAIN` |
| Right | `UNDO_ANY` on that branch | `ADOPT` on `MAIN`, and the highest `edge(signer, c)` (undo spec V3) over the adopted control ops `c` that reach an op outside `source` |
| Valid iff | the branch is not `MAIN`; `pieces` is not empty; each `op` is in `replay_past` and on the same branch; each range is non-empty and inside its op | `source ≠ MAIN`; each op of `frontier` is a text or tree op on `source`; `frontier` and `reviewed` lie in `ledger_past` |

A range counts characters of an `Insert` or targets of a `Delete`. A `Move` or a control op is one piece. `reviewed` holds the `MAIN` heads the signer saw. It changes no text and serves the interference report.

**Effect of a receipt `R`.** It *adopts* the ops on `source` in `closure(frontier)`, the closure over both dependency sets. They are visible on `MAIN` from then on. Receipts add up, and none closes a proposal. So an op on `MAIN` can have a parent on a proposal. The author of a piece is its op's. Its approvers are the signers of the ops with `ADOPT` that brought it to `MAIN`, or back, and showed it (DESIGN.md §5.1).

**Effect of a `Decline`,** beside `Undo` and `Revert`. It is a control op. A control op is *effective* iff no effective `Revert` lists it and no effective `Decline` names it. A piece is *declined* iff an effective `Decline` names it.

- A declined character is not visible.
- A declined target is not hidden by that `Delete`. Its other targets are.
- A declined `Move` is left out of the replay, like an undone one.
- An `Undo` never covers a `Decline`. A `Revert` may list it, and its `level` is `UNDO_ANY`.

**`ADOPT`** (a new bit, for `MAIN`) is needed on `MAIN` by a receipt, and besides its undo right by:

1. a `Revert` that lists a control op from a proposal;
2. an `Undo` that covers a correction by hand: an op on the proposal that deletes text, or moves a node, that someone else wrote or moved there;
3. a control op `o` that *uncovers* a proposal's character `c`: `MAIN` shows `c` right after `o` and not before; a proposal's `Delete` of `c` is undone then, and that target is not declined; and no op in the past of `o` that needed `ADOPT` had shown `c`.

Rule 3 reads only the past of `o`. *Derived:* a replica can keep, per proposal character, the earliest ops with `ADOPT` that showed it, usually one receipt. But stage 10 (authorization) needs no text today, so this check belongs in stage 11.

**A v1 reader** refuses both kinds (`UnsupportedRules`) and stores neither. An op has rules version 2 iff its kind is new or a dependency has version 2 (D31). So every op written on top of adopted text is version 2 as well, and so is any grant written by someone who holds a receipt. A device that is not updated sees none of these.

**What clients must do.** *Undo the agent* undoes its oldest intent first; otherwise rule 3 can ask for `ADOPT`. *Merge in full* cancels declines on the proposal, then signs the receipt, then cancels declines on `MAIN`. *Adopt* declines again what `MAIN` declines and the proposal no longer does.

## The designs by cause of failure

Histories of the default tiers that fail for this cause ([results](../../../experiments/adoption-model/results/)). *S:* fails in a scenario. *R:* first seen in the release tiers, which ran for C1r and C1ru only; `?` marks a design they did not run on.

| Cause, with its shortest history | C1 whole ops | C1r ranges | **C1ru** | C2 edits | C3 copies | C4 one intent per part |
|---|---:|---:|---:|---:|---:|---:|
| **A refusal by hand is tied to no part.** Agent writes `12`; delete `1` by hand, adopt: `ab2` (C1). Agent deletes `ab`; type `a` again, adopt: `a` (C2, C4). No signed fact says what was refused (P5, P6) | 2,192 | – | – | 3,342 | – | 1,620 |
| **And it outlives an undo of the agent:** then `a` instead of `ab` in C1, `aab` in C2 and C4 (P2, P3, P4, P9) | 176 | – | – | 288 | – | 176 |
| **A move refused by moving back stays** after the agent is undone (P4) | – | – | – | 16 | – | – |
| **Two adoptions make two copies.** Agent writes `12`; two people adopt `2`: `ab22` (P2, P3, P9) | – | – | – | – | 1,842,566 | – |
| **A copy is another op.** A person had deleted the text already: the agent's delete finds nothing to copy, and stays open (P6). Three more of this kind are in [`default-C3.md`](../../../experiments/adoption-model/results/default-C3.md) (P3, P6, P7) | – | – | – | – | 45,154 | – |
| **An undo right shows text no one approved.** Agent writes `11`, deletes it; adopt; undo the delete: `ab11` (P8) | S | S, R | – | S | S | S |
| **One action is several undos,** and a peer has some of them (P4, P8) | ? | R | R | ? | ? | 32 |
| **A place no one saw,** after one of two moves is undone (P8) | ? | R | R | ? | ? | ? |
| **Text beside a replacement.** Agent replaces `ab` by `12`; adopt; a person types `m` before it: `m12`, not reported (P7) | 1,576 | 1,400 | 1,400 | 2,120 | 368,782 | 1,736 |

The controls r1 and r2 fail as their reviews recorded.

## Limits of `C1ru`

Every cause left in the release tiers, with its number of histories.

- **Decided under an undo, seen at the redo.**
  - Decline `1` of `12`, adopt, undo the agent, restore `1` (`ADOPT`), redo with an undo right: `ab12` (2,160; places 1,552). This needs no rule: someone with `ADOPT` signed the restore, and only the undo still hid it. Rule 3 without its condition on deletes would stop these redos too, and nothing else. Then a person would need an approver to redo their own undo.
  - The mirror image (16,320): `P` has adopted `12`. While the agent is undone, `P` signs a receipt that brings `Q`'s decline of `1`. `MAIN` shows `P` no change, and `ab2` after the redo. (The model takes it that a signer has no wish about text an undo hides.) A client must list what a receipt declines, not only what changes on screen.
  - A dispute about text that is undone is reported only at the redo (1,366).
- **Places** (73,670, and 84 that showed only inside one command). The agent moves `n` into `Q`, then `Q` into `n`. The second move closes a cycle and is skipped. Undo the first, and `Q` moves into `n`, which no one saw. In 432 histories a person's concurrent move is affected too. A counterpart of rule 3 catches later moves of the *same* node, and misses this. Naming this too would refuse *undo the agent* to someone with an undo right alone.
- **Two cancellations side by side** (48). The agent's `1` is deleted by the agent and declined by `Q`. `P` cancels the decline, `D` undoes the delete, neither knowing of the other. Each alone shows `ab2`, both together `ab12`, unreported. No rule that reads one op's past can see it.
- **A dispute counts as settled by any later approval that knows it,** also one about another part (406). Clients should show open disputes before signing.
- **Half of *undo the agent*** can be redone by a peer that has only that half (528), as under v1 (*derived*).
- **Beside a replacement.** S2 §2.2, which the owner signed for stale edits, lets text typed just outside a replaced run stand, and does not ask for its neighbours. P7(b) is stricter. The design follows S2, and P7(b) stays as it was: 1,400 and 112 default histories, 143,155 and 12,831 in the release tiers. In 351 more, an insertion touches the replaced run (`3m12`). There S2 would object and the detector does not, since it sees one change.

**The interference detector** is no part of the format.

- *False alarms stay open.* When two people adopt the same proposal side by side, 72 of 96 histories report interference, always falsely. One refinement brings that to 0 and more than halves all false reports, but loses 204 of 5,708 true ones ([numbers](../../../experiments/adoption-model/results/false-alarms.md)). It is not taken.
- *One gap is closed.* The detector now also looks at ops that the signer knew on the proposal, but that reached `MAIN` later. That reports 967 more broken histories in the release tiers, for 112 more false reports in 5 million.

## Undo horizon and size (*derived*)

**Horizon.** Under D30, a `Revert` acts only on ops above the horizon it knows. Once the horizon passes a declined op, the part can never be restored, and *merge in full* fails with `InvalidRevert` or restores only some parts. A new `Decline` of such an op has no effect either. C1, C2 and C4 share this; C3 copies anew. A question for [`epochs-v2.md`](../../work/epochs-v2.md): may the horizon pass a proposal that still has pending or declined pieces? If not, an abandoned proposal needs a way to be closed.

**Size.** A receipt takes `197 + 32 × (|parents| + |auth_deps| + |frontier| + |reviewed|)` bytes. (S2 §2.2 counts 213 for an `Insert`. Less its 9 bytes of payload and the 32 of its `DocId`, plus 25 for the kind, `source` and two set lengths.) It grows with the documents touched, not with the ops: about 360 bytes for one document. r2's list met the 1 MiB bound at 32,768 ops. The model puts all `MAIN` heads into `reviewed`; those of the tree and the touched documents should do. A `Decline` takes 40 bytes per range, and may be split, since `MAIN` shows none of it before the receipt.

## What this rests on

- **Bounds.** Base `ab`; six text seeds and two tree seeds of one agent; two replicas; up to 3 commands in the default tiers, and 4 or 5 in the release tiers.
- **The reduction argument** (DESIGN.md §7.1) lets the search skip orders of steps. It rests on three facts: a property reads the history and never the order of steps; commands of two replicas that did not read each other commute; and only concurrent ops compare IDs. It is a *candidate proof*, checked against runs without reductions: every seed at 2 commands, one at 3, for every design.
- **Independent checks.** The v1 kernels agree with the model on every history of the default tiers that v1 can express. Each of 61 deliberate faults is caught by a test.
- **Not covered.** Three replicas out of step, two proposals, a new document: scenarios only. Not at all: the horizon, encodings, signers and grants, performance, sync, edits longer than one character.

## For the owner

1. **Opposite choices.** The agent writes `X` and `Y`; `P` keeps only `X`, `Q` only `Y`.
   - *A refusal wins* (today): nothing is left, and a dispute is reported. **Suggested:** nothing enters that someone refused, and a restore brings each part back.
   - *An approval wins:* `XY`, and a dispute.
2. **Typing at the start of a kept paragraph.** `ab22`, a person types `3` before `22`, then the first paragraph is merged.
   - `ab3112` (today): the `3` stays with `b`. **Suggested.**
   - `ab1132`: only with copies (C3), or an `Insert` that can name a hidden neighbour, which v1 cannot.
3. **A part proposed again.** `11` is declined, the agent proposes it again, then *merge in full*.
   - `ab111122` (today). **Suggested,** with a client that shows the declined part before it restores it.
   - `ab1122`: needs a field that ties a new op to the part it replaces.
4. **Rule 3.** The agent writes `11` and deletes it; both are adopted. Someone with an undo right undoes the delete.
   - *With the rule:* refused, and `ab` stays. **Suggested.** The cost is an authorization check that reads text.
   - *Without:* `ab11`, with the adopter as approver of text they never saw.
5. **The gate of spike 4** (roadmap, Phase 4). All six designs pass it as written, so it decides nothing. Suggested additions, on the same two stores:
   - refuse half of *one* insert, delete and replacement, then merge and undo;
   - edit the kept paragraph at its start too, against the text chosen in 2;
   - deliver the decline without its receipt;
   - two reviewers with opposite choices, against 1;
   - try to restore, and to undo the agent's own delete, without `ADOPT`: both are refused.
