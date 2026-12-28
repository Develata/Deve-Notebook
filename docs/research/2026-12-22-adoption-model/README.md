# Partial adoption: what an executable model says about six designs

> Historical record. For current scope and status see [work/adoption.md](../../work/adoption.md).

Status: **approved by the owner as the basis for the spec** ([D96](../2026-11-18-decision-log.md), 2026-12-22). It is not the spec, and fixes no format. Written by Claude on 2026-12-22 for steps 1 and 2 of [`docs/work/adoption.md`](../../work/adoption.md). The model is [`experiments/adoption-model`](../../../experiments/adoption-model/). Its [`DESIGN.md`](../../../experiments/adoption-model/DESIGN.md) defines the terms, properties (P1 to P9) and commands used here; its §8 lists every change to a definition. That note was reviewed twice: [r1](design-review-agy-r1.md), [r2](design-review-agy-r2.md). This study was reviewed twice: [r1](study-review-agy-r1.md), not passed, and [r2](study-review-agy-r2.md), passed with three should-fixes. This version answers them; nobody has reviewed that.

*Run* means exhaustive within the bounds below. *Derived* means argued, not run.

## Recommendation

Take **the format of `C1r`**: a new op `Decline` that refuses character ranges, and a receipt that names a frontier. Whether a third admission rule joins it, which makes it `C1ru`, was question 4; the owner took `C1r`.

- It keeps the proposal's own ops, so authors, order and undo stay as in v1. Text appears twice only if the agent proposes it twice.
- In the default tiers (86,449 histories) it fails one property, because it follows the owner's rule for stale edits.
- In the release tiers (19.7 million histories) it has the limits listed below. In 26,055 of them `MAIN` ends with text that the agent had deleted and that nobody with `ADOPT` signed for. If the engine or the format refuses the undo that shows it, 828 are left, where two ops that do not know each other show it together.

**Changed since the first review.** The first version recommended the third rule. As it was, the rule refused a person the undo of their own edit; that is repaired. But the first version took the 828 histories for 48, and did not see that one signer can write both ops. So I now suggest that the engine refuses and reports instead.

## What the format gains

One capability, two payload kinds, two admission rules (or three). No v1 op changes.

| | `Decline` (new kind) | `AdoptionReceipt` (`0x13`, reserved) |
|---|---|---|
| Fields | `pieces: list<{op: OpId, from: u32, to: u32}>` | `source: BranchId`, `frontier: set<OpId>`, `reviewed: set<OpId>` |
| Envelope | target `Doc` or `Tree`, on the proposal's branch | target `Repository`, on `MAIN` |
| Right | `UNDO_ANY` on that branch | `ADOPT` on `MAIN`, whatever the source; and the highest `edge(signer, c)` (undo spec V3) over all adopted control ops `c`, new or not, that reach an op outside `source` |
| Valid iff | the branch is not `MAIN`; `pieces` is not empty and in canonical form; each `op` is an `Insert`, `Delete` or `Move` in `replay_past` on the same branch; each range is non-empty and inside its op | `source ≠ MAIN`; `frontier` is not empty; each op of it is a text or tree op on `source`; `frontier` and `reviewed` lie in `ledger_past` |

- **Ranges** are half-open, `[from, to)`. They count the Unicode scalars of an `Insert`, and the targets of a `Delete` in the order in which its author saw them: that of the visible text at its `parents`. A `Move` is `{op, 0, 1}`.
- **Canonical form:** sorted by `op`, then `from`; disjoint; not touching. Anything else is invalid. (The model lists single characters and targets, so it does not test this.)
- **`reviewed`** holds heads of `MAIN` that the signer saw: text and tree ops visible there at `past(R)`. Those of the tree and of the touched documents should do; the model puts all, and does not check them. The field changes no text and serves the interference report.
- **Left to the spec:** what else `reviewed` may hold; which receipt is the witness if several adopted a parent, and whether one that is reached through another parent must be listed; whether a `Decline` of an op below the undo horizon is invalid or does nothing; the order of `OpId`s; codes and stages.

**Effect of a receipt `R`.** It *adopts* the text and tree ops on `source` in `closure(frontier)`, the closure over both dependency sets, `frontier` included. They are visible on `MAIN` from then on. Receipts add up, and none closes a proposal. The author of a piece is its op's. Its approvers are the signers of the ops with `ADOPT` that brought it to `MAIN`, or back, and showed it (DESIGN.md §5.1).

- An op on `MAIN` can have a parent on a proposal. A receipt that adopted the parent is then a required witness in `auth_deps`.
- *Derived:* so a proposal can rest on another one only through a receipt for it. The closure reaches the other's ops, but `R` does not adopt them: they are on `MAIN` already.
- A receipt is no control op. No `Undo` covers it, and no `Revert` lists it. *Undo an adoption* is one `Undo` on `MAIN` per intent of the primary ops that the receipt newly adopted. *Derived:* an intent that an earlier receipt brought in part is undone whole.

**Effect of a `Decline`,** a control op beside `Undo` and `Revert`. Which control ops are *effective* stays v1's rule. A piece is *declined* iff an effective `Decline` names it.

- A declined character is not visible. A declined target is not hidden by that `Delete`; its other targets are. A declined `Move` is left out of the replay, like an undone one.
- An `Undo` never covers a `Decline`. A `Revert` may list it. In V3, `level(d) = UNDO_ANY` for every `Decline` `d`, so cancelling even one's own takes `UNDO_ANY`.
- **A control op cannot be declined.** A reviewer refuses the agent's `Undo` or `Revert` by a v1 `Revert` on the proposal. So `reach` and `edge` stay v1's. *Run:* both forms agree in 242,995 histories, 24,136 of them with such a refusal, on what is shown, undone, needed, declined, disputed and failed ([counts](../../../experiments/adoption-model/results/control-refusals.md)).
- **One thing is lost by that.** The kind no longer says that the op is a refusal; it can also be a second author's redo, which then reads as *declined* by that author. So *merge in full* leaves it alone, where it cancelled a `Decline`. The agent writes `1` and withdraws it, a reviewer refuses the withdrawal, then *merge in full*: `ab1`, not `ab`. Whoever wants `ab` cancels the `Revert` by name.

**`ADOPT`** (a new bit, for `MAIN`) is needed on `MAIN` by a receipt, and besides its undo right by:

1. a `Revert` that lists a control op from a proposal;
2. an `Undo` that covers a correction by hand: an op on the proposal that deletes text which someone else wrote there, or that moves a node which someone else had moved there in any `Move` of its `replay_past`, undone, declined and skipped ones included;
3. (`C1ru` only) a control op `o` that *uncovers* a proposal's character `c`. That is: `MAIN` shows `c` right after `o`; a proposal's `Delete` of `c` is undone then, and that target is not declined; and `MAIN` shows `c` neither at `past(o)`, nor at `past(z)` or right after `z` for any single op `z` in the past of `o`. So `o` is the first op to show `c`. Whether `z` had `ADOPT` does not matter, so nothing here is recursive.

**A v1 reader** refuses both kinds (`UnsupportedRules`) and stores neither. An op has rules version 2 iff its kind is new or a dependency has version 2 (D31). So every op written on top of adopted text is version 2 as well, and so is any grant written by someone who holds a receipt. A device that is not updated sees none of these.

**What the engine must do.** *Merge in full* cancels declines on the proposal, then signs the receipt, then cancels declines on `MAIN`. *Adopt* declines again what `MAIN` declines and the proposal no longer does. *Undo the agent* undoes its oldest intent first; otherwise it can show deleted text on the way.

## The designs by cause of failure

Histories of the default tiers that fail for this cause, and the property that counts them ([results](../../../experiments/adoption-model/results/)). Compare causes, not counts: C3 ran 34 times as many histories as C1r. *S:* fails in a scenario. *R:* first seen in the release tiers, which ran for C1r and C1ru only; `?` marks a design they did not run on.

| Cause, with its shortest history | C1 whole ops | **C1r** ranges | C1ru and rule 3 | C2 edits | C3 copies | C4 one intent per part |
|---|---:|---:|---:|---:|---:|---:|
| *Histories run* | 96,055 | 86,449 | 86,449 | 100,048 | 2,972,737 | 91,345 |
| **A refusal by hand is tied to no part.** Agent writes `12`; delete `1` by hand, adopt: `ab2` (C1). Agent deletes `ab`; type `a` again, adopt: `a` (C2, C4). No signed fact says what was refused | 2,192 (P6) | – | – | 3,342 (P6) | – | 1,620 (P6) |
| **And it outlives an undo of the agent:** then `a` instead of `ab` in C1, `aab` in C2 and C4 | 176 (P4) | – | – | 288 (P2) | – | 176 (P2) |
| **A move refused by moving back stays** after the agent is undone | – | – | – | 16 (P4) | – | – |
| **Two adoptions make two copies.** Agent writes `12`; two people adopt `2`: `ab22` | – | – | – | – | 1,842,566 (P2) | – |
| **A copy is another op.** A person had deleted the text already: the agent's delete finds nothing to copy, and stays open. Three more of this kind are in [`default-C3.md`](../../../experiments/adoption-model/results/default-C3.md) | – | – | – | – | 45,154 (P6) | – |
| **An undo right shows text no one approved.** Agent writes `11`, deletes it; adopt; undo the delete: `ab11` (P8) | S | S, R | – | S | S | S |
| **Two ops side by side show it,** neither alone (no property names this; see question 4) | ? | R | R | ? | ? | ? |
| **One action is several undos,** and a peer has some of them (P4, P8) | ? | R | R | ? | ? | 32 (P8) |
| **A place no one saw,** after one of two moves is undone (P8) | ? | R | R | ? | ? | ? |
| **Text beside a replacement.** Agent replaces `ab` by `12`; adopt; a person types `m` before it: `m12`, not reported (P7) | 1,576 | 1,400 | 1,400 | 2,120 | 368,782 | 1,736 |

The controls r1 and r2 fail as their reviews recorded.

## Limits

Every cause left in the release tiers of `C1ru`, with its number of histories. C1r has all of them too. *Added:* from one more tier of 7.9 million histories, where a person undoes an edit of their own and a reviewer refuses a control op.

- **Decided under an undo, seen at the redo.**
  - Decline `1` of `12`, adopt, undo the agent, restore `1` (`ADOPT`), redo with an undo right: `ab12` (2,160; places 1,552). This needs no rule: someone with `ADOPT` signed the restore. Rule 3 without its condition on deletes would stop these redos too (on the one seed where that ran, nothing else), and a person would need an approver to redo their own undo.
  - The mirror image (16,320): `P` has adopted `12`. While the agent is undone, `P` signs a receipt that brings `Q`'s decline of `1`. `MAIN` shows `P` no change, and `ab2` after the redo. The count rests on a convention: a signer has no wish about text an undo hides. A client must list what a receipt declines, not only what changes on screen.
  - A dispute about text that is undone is reported only at the redo (1,366).
- **Places** (73,670, and 84 that showed only inside one command). The agent moves `n` into `Q`, then `Q` into `n`. The second move closes a cycle and is skipped. Undo the first, and `Q` moves into `n`, which no one saw. In 432 histories a person's concurrent move is affected too. The same happens when a person undoes their *own* move that closed a cycle with the agent's (*added*, 13,312). A rule against this would refuse *undo the agent*, and the undo of one's own move, to someone without `ADOPT`.
- **Two ops side by side** show unapproved text that neither shows alone (828). The agent writes `12` and deletes `1`. `Q` declines `1` as well; `P` cancels that while `D` undoes the delete (396). Or `D` undoes both of the agent's ops, and `P`, who has only the undo of the insert, redoes it (432; some also count under *half a command* below). Each time `ab12`. Neither detector looks for it; the report below does.
- **A dispute counts as settled by any later approval that knows it,** also one about another part (406). Clients should show open disputes before signing.
- **Half a command.** Half of *undo the agent* can be redone by a peer that has only that half (528), as under v1 (*derived*). A peer that has the receipt of a *merge in full* without its last op sees a restored part hidden (*added*, 256).
- **Beside a replacement.** S2 §2.2, which the owner signed for stale edits, lets text typed just outside a replaced run stand, and does not ask for its neighbours. The design follows S2; P7(b) is stricter and stays as it was (143,155 and 12,831). In 351 more, an insertion touches the replaced run (`3m12`). There S2 would object and the detector does not, since it sees one change.

**The interference detector** is no part of the format.

- *False alarms stay open.* When two people adopt the same proposal side by side, 72 of 96 histories report interference, always falsely. One refinement brings that to 0 and more than halves all false reports, but loses 204 of 5,708 true ones ([numbers](../../../experiments/adoption-model/results/false-alarms.md)). It is not taken.
- *One gap is closed.* The detector now also looks at ops that the signer knew on the proposal, but that reached `MAIN` later. In the release tiers of C1ru that leaves 1,313 fewer broken histories unreported, counted per cause, for 112 more false reports in 5 million ([both side by side](../../../experiments/adoption-model/results/detector-clause.md)).

**The report of unapproved text** (question 4) is no part of the format either. It names a proposal's character `c` at a version `V` iff `MAIN` shows `c` at `V`; a `Delete` of `c` on the proposal is undone at `V`, and does not have that target declined; and no op `z ∈ V` on `MAIN` clears `c`. `z` clears `c` iff

- its signer held `ADOPT` on `MAIN` (the model gives rights to actors and has no grants; *derived:* an engine reads this from the grant that `z` names);
- `MAIN` shows `c` right after `z`; and
- `MAIN` does not show `c` at `past(z)`, or `z` *releases* `c`: a receipt that brings a restore of `c`, or an op that cancels what hid `c`.

So an approval of something else clears nothing, even one for the same proposal. Someone with `ADOPT` signs for the text by an undo and a redo. The signer must have *held* `ADOPT`, not *needed* it: in `C1r` an undo needs none, so nobody could sign for what an undo shows. The counts are histories where the report names something at the end, with every op delivered: 26,055 in `C1r`, 828 in `C1ru`. The wording of the last version, which any op that needed `ADOPT` cleared, gave 48,020 and 828 ([four wordings](../../../experiments/adoption-model/results/unapproved-text.md)).

## Undo horizon and size (*derived*)

**Horizon.** Under D30, a `Revert` acts only on ops above the horizon it knows. Once the horizon passes a declined op, the part can never be restored, and *merge in full* fails with `InvalidRevert` or restores only some parts. A new `Decline` of such an op has no effect either. C1, C2 and C4 share this; C3 copies anew. A question for [`epochs-v2.md`](../../work/epochs-v2.md): may the horizon pass a proposal that still has pending or declined pieces? If not, an abandoned proposal needs a way to be closed.

**Size.** A receipt takes `197 + 32 × (|parents| + |auth_deps| + |frontier| + |reviewed|)` bytes. That is S2 §2.2's 213 for an `Insert`, less 41 for its payload and `DocId`, plus 25 for the kind, `source` and two set lengths. It grows with the documents touched, not with the ops: about 360 bytes for one document. A `Decline` takes 40 bytes per range, and may be split.

## What this rests on

- **Bounds.** Base `ab`; six text seeds and two tree seeds of one agent; two replicas; up to 3 commands in the default tiers, 4 or 5 in the release tiers, 4 in the added one. The review's history on rule 3 lies beyond them, and has a seed of its own.
- **The reduction argument** (DESIGN.md §7.1) lets the search skip orders of steps. It is a *candidate proof*. Runs without reductions agree for every design: every seed at 2 commands, and one text seed at 3, with the commands of spike 4 only. Except on two small seeds at 2 commands (one for C3), these runs name full dependencies.
- **Independent checks.** The v1 kernels agree with the model on every history of the default tiers that v1 can express; for C3 only up to 2 commands. Each of 72 deliberate faults is caught by a test.
- **Only scenarios cover** three replicas out of step, two proposals, a new document.
- **Not covered:** minimal dependencies in the release and added tiers; a reviewer or an undoing device that lacks an op of the agent which its own replica holds, since `Q` and `D` share the agent's; the horizon, encodings, signers and grants, performance, sync, edits longer than one character.

## For the owner

**The owner took all five suggested answers on 2026-12-22 (D96).** The alternatives stay here as they were put.

1. **Opposite choices.** The agent writes `X` and `Y`; `P` keeps only `X`, `Q` only `Y`.
   - *A refusal wins* (today): nothing is left, and a dispute is reported. **Suggested:** nothing enters that someone refused, and a restore brings each part back.
   - *An approval wins:* `XY`, and a dispute. This changes what a `Decline` does, not only a report: an effective one would no longer always hide its piece.
2. **Typing at the start of a kept paragraph.** `ab22`, a person types `3` before `22`, then the first paragraph is merged.
   - `ab3112` (today): the `3` stays with `b`. **Suggested.**
   - `ab1132`: only with copies (C3), or an `Insert` that can name a hidden neighbour, which v1 cannot.
3. **A part proposed again.** `11` is declined, the agent proposes it again, then *merge in full*.
   - `ab111122` (today). **Suggested,** with a client that shows the declined part before it restores it.
   - `ab1122`: needs a field that ties a new op to the part it replaces.
4. **Text that the agent had deleted.** The agent writes `11` and deletes it; both are adopted. Someone with an undo right and no `ADOPT` undoes the delete. `MAIN` would show `ab11`, and name the adopter as a joint approver of text they never saw.
   - *The engine refuses it* (`C1r`), before it signs, by the predicate of rule 3. All commands of a device go through one engine, so this holds for the command line, the agents and the editor alike, and the format gains nothing. Two cases remain, and the report names both: two ops that honest engines admitted side by side, and an op signed by a changed program. **Suggested.** A later rules version can still add the rule.
   - *Rule 3 in the format as well* (`C1ru`). Then every peer refuses the op too, which stops one thing more: a single op of a changed program. Two ops side by side still pass, so the report is needed all the same. The cost is an authorization check that reads what `MAIN` showed at every op of the past. *Derived:* a replica can keep, per proposal character that a proposal deleted, the first versions that showed it, those that join concurrent ops included. Stage 10 needs no text today, so the check belongs in stage 11.
   - *Neither:* `ab11`, unreported.

   A signer who wants to get past rule 3 writes the two ops alone. They undo the insert, then the delete, and redo the insert in an op that does not name the second undo. Or they name the text in a `Delete` of their own that leaves out the agent's, and undo both deletes side by side. Each op passes, and together they show `ab11`. *Derived:* every rule that reads the past of one op, and that lets an undo right undo the agent and take that back, has this gap. Nothing here covers places.
5. **The gate of spike 4** (roadmap, Phase 4). All six designs pass it as written, so it decides nothing. Suggested additions, on the same two stores:
   - refuse half of *one* insert, delete and replacement, then merge and undo;
   - edit the kept paragraph at its start too, against the text chosen in 2;
   - deliver the decline without its receipt;
   - two reviewers with opposite choices, against 1;
   - try to restore without `ADOPT`, which is refused; and to undo the agent's own delete without it, against 4.
