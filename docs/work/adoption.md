# Adoption receipts: a rules version after v1

- **Phase:** before the spike 4 gate of roadmap Phase 4.
- **Decision:** D33 (owner, 2026-11-24). `AdoptionReceipt` (payload tag `0x13`) is reserved and invalid under rules v1. Adoption, partial adoption included, arrives with a later rules version. [Local deletion](5b-cut.md) needs no new rules version (D167).
- **Status:** steps 1 and 2 are done. D96 approved the design. The [rules 2 draft](adoption-spec.md) incorporates D176 and the cross-model review fixes. Its §7 proposes one paged read, `proposal.preview`, from the host's trial of the requested write. Step 3 awaits the owner's signature on the whole draft.
- **Docs it updates:**
  - this file;
  - architecture §6 and the concept table, if the design changes what they say;
  - ADR 0024, decision 6;
  - roadmap Phase 4.

## Goal

The goal is to bring proposal ops onto the main line (ADR 0018), including partial adoption. The design must pass roadmap Phase 4 spike 4 on two stores:

1. an agent writes two paragraphs;
2. only the second is adopted;
3. a person changes one character;
4. the original proposal is merged in full;
5. another device undoes the agent's transaction.

At the end, content appears once, the person's change stays, and the original author and the approver are distinguishable.

All six designs of the study pass this, so D96 adds five scenarios, on the same two stores:

1. The reviewer refuses half of *one* insert, of *one* delete and of *one* replacement. Then the proposal is merged in full, and the agent is undone.
2. The person edits at the start of the kept paragraph too. After the merge in full, their text stays with what stood before it (`ab3112`).
3. A device receives the decline without its receipt.
4. Two reviewers make opposite choices. Neither part shows, the dispute is reported, and a restore brings each part back.
5. Someone without `ADOPT` tries to restore a part, directly or through a chain of Reverts, and every peer refuses the restoring op. They try to undo the agent's own delete where it first reveals deleted proposal text, and the engine refuses to sign.

## Method

Validate the design with a model before specifying its bytes.

1. **A model with replay.** *Done:* [`experiments/adoption-model`](../../experiments/adoption-model/), with its own judge, since `ReferenceText` cannot express a declined part. On v1 histories the judge is checked against `ReferenceText` and `MoveTree`. The [study](../research/2026-12-22-adoption-model/README.md) compares six designs.
   - It is built on `ReferenceText` and `MoveTree`, which provide the undo semantics.
   - It covers branch views and receipts.
   - It explores bounded histories exhaustively: every arrival order on two replicas, including sync prefixes.
2. **The scenarios that broke the earlier designs**, as the model's minimum suite (below). *Done,* in the same model.
3. **Then the spec**, the new kinds and their rules version, a cross-model review, and owner sign-off.

## What the spec has to settle

The draft specifies the study's `C1r` with the choices of D96 and D176. It covers the following questions.

- **The format:** the tag of `Decline`, the bytes of both kinds, the rules version, the `ADOPT` bit, the order of `OpId`s in a set, error codes and stages.
- **Receipt evidence.** The engine includes the approver's MAIN heads for Tree and each affected Doc in the signed past (§6). The receipt payload contains just the source and frontier.
- **Witnesses:** which receipt an op names if several adopted its parent, and whether it must list one that it reaches through another parent.
- **Local deletion.** §8 uses 5b starts in place of an undo horizon. Proposal ops remain outside the deletable prefix.
- **What is no admission rule** but the engine's or a client's duty:
  - the order of the ops in *merge in full*, *adopt* and *undo the agent*;
  - the check for `ADOPT` before an undo, and the report of unapproved text (D96, item 4), with the signed fact that says whether an op's signer held `ADOPT`: the model has no grants;
  - before a person or agent confirms any of the six writes, showing the plan, remaining controls, receipt refusals, declined originals before restoration, open disputes and changes to text and tree. Part F checks the preview against the actual write (§10).

## Input: what failed, and why

**r1: approver-generated ops with a source map.** Recorded in [the r1 review](../research/2026-11-23-b5-r1-codex-review.md), blocker 6, and ADR 0024's r4 review, blocker 7.

- **Undoing the agent leaves its text.** A generated op authored by the approver survives "undo the agent", under the approver's name.
- **Ordering is left to chance.** A later-merged original and its rewrite are concurrent inserts at one position, so the tie-break orders them.
- **Authoring as the agent breaks authorization.** If generated ops carried the agent as author, the approver's key would need a grant to sign as the agent.
- **A rewritten source can be adopted again later.**

**r2: reuse only, with decline edits on the proposal.** Recorded in [the r2 review](../research/2026-11-24-b5-r2-codex-review.md), blockers 3–5 and should-fix items 8–11.

- **Delete-dependent edits.** An agent's edit that depends on its own delete cannot be partially adopted while keeping the deleted character's identity.
- **Full merge after a pure reuse.** Undoing a receipt's intent has nothing to cover, which is `EmptyUndo`.
- **A sync prefix.** A peer that has the decline but not its receipt can adopt the decline as a permanent review edit.
- **Concurrent receipts.** Two receipts that each decline the other's choice leave both choices hidden.
- **Tree declines.** A compensating move can override a concurrent move by a person.
- **Receipt size.** A large closed set does not fit in one 1 MiB op.
- **The undo horizon.** In the earlier epoch design, declines that pass the horizon can no longer be undone by a full merge.
- **A person's edit at a paragraph start** moves relative to a paragraph that a later merge restores.

## Constraints already fixed by Op v1 (`1b-b5.md`)

- **Branches.** `BranchId`; `MAIN` is all zero. Under v1 a proposal op is visible only on its own branch, and a proposal view includes `MAIN`.
- **Grants.** A grant's scope names `MAIN` and a proposal selector. Rules v1 has no `ADOPT` capability bit; the adoption version adds one.
- **Every op keeps its author and intent.** Undo covers by intent key (undo spec §1).
- **Version-monotonic dependencies** (D31). A receipt in a later rules version may depend on rules v1 ops, but no v1 op can depend on a receipt.
