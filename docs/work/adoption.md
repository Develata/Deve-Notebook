# Adoption receipts: a rules version after v1

- **Phase:** before the spike 4 gate of roadmap Phase 4.
- **Decision:** D33 (owner, 2026-11-24). `AdoptionReceipt` (payload tag `0x13`) is reserved and invalid under rules v1. Adoption, partial adoption included, arrives with a later rules version. Whether that is the same version as the epoch protocol of [epochs-v2.md](epochs-v2.md) is open.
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

## Method

Two designs went through B5 and each produced new classes of blocker. Like the epoch protocol, adoption therefore starts from a model, not prose:

1. **A model with replay.**
   - It is built on `ReferenceText` and `MoveTree`, which provide the undo semantics.
   - It covers branch views and receipts.
   - It explores bounded histories exhaustively: every arrival order on two replicas, including sync prefixes.
2. **The scenarios that broke the earlier designs**, as the model's minimum suite (below).
3. **Then the spec**, the new kind and its rules version, a cross-model review, and owner sign-off.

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
- **The undo horizon.** Declines that pass a rules v2 horizon can no longer be undone by a full merge.
- **A person's edit at a paragraph start** moves relative to a paragraph that a later merge restores.

## Constraints already fixed by Op v1 (`1b-b5.md`)

- **Branches.** `BranchId`; `MAIN` is all zero. Under v1 a proposal op is visible only on its own branch, and a proposal view includes `MAIN`.
- **Grants.** A grant's scope names `MAIN` and a proposal selector. Rules v1 has no `ADOPT` capability bit; the adoption version adds one.
- **Every op keeps its author and intent.** Undo covers by intent key (undo spec §1).
- **Version-monotonic dependencies** (D31). A receipt in a later rules version may depend on rules v1 ops, but no v1 op can depend on a receipt.
