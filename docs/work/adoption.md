# Rules 2 acceptance for adoption, whole decisions and fixed forks

- **Phase:** before the spike 4 gate of roadmap Phase 4.
- **Decision:** D33 (owner, 2026-11-24). `AdoptionReceipt` (payload tag `0x13`) is reserved and invalid under rules v1. Adoption, partial adoption included, arrives with a later rules version. [Local deletion](5b-cut.md) needs no new rules version (D167).
- **Status.** D177 signed the baseline at `3f72f29bc`. The [replacement text](adoption-spec.md) and [ADR 0030](../adr/0030-rules-version-2.md) implement D178–179 on paper. Both and the [byte annex](adoption-store.md) are reviewed. Two repairs of the annex are open: the messages that carry a line, and no rows for ordinary events. They come before part A. The bytes remain open.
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

## Additional checks for D178

Run these through the real host and reopen both stores after each step. Keep the spike and all five
D96 cases above. For controls “decline” means Cancel of another author's control item. For primary
pieces it means a Mask on the original line. Record frame IDs, item addresses, visible text, placement,
signer and grant, waiting reasons and retry receipts. Compare identities even when text is unchanged.

1. Rename “notes” to “theorem” and write 甲 and 乙 in two documents under one key. Deliver the whole Undo
   before 乙. The peer still has “theorem” and 甲. After 乙 arrives the two texts are empty and the name
   is “notes”. Anchor the decision. Redo only 乙, then the rest. Reopen the anchor to recover “notes”
   and two empty texts. A version containing part of the decision must be impossible.
2. Two devices undo the same “still”. Redo either Undo alone. The other still hides the word.
   Retry the same request after losing the answer. Check its original ID and next base.
3. From “old” create a fork after MAIN has changed it to “old!”, renamed the file and trashed it.
   On the fork edit to “old?”. Check the original placement and the unchanged MAIN folder.
   Follow the chosen MAIN cut explicitly. Only now does the move reach the fork.
4. Fork again after a guarded Undo. Relay and restore through both lines. Try insufficient grants.
   Submit two distinct signed approvals for the same work. Check two approvals and one original.
   Taking the unchanged snapshot again by command yields an empty plan.
   Verify proposal evidence that carries an Undo without ordering replay.
5. Repeat the spike with a second agent key. Undo both keys together. A peer must never save one key alone.
   Include opposite concurrent refusals, overlapping deletes, approval inheritance and first visibility.
   Preview each review at the same cut. Check a changed base, and on write check exact size and refusal.

6. Use the same author on a second device. Start with own_forks alone. Exercise one combined grant
   and its revocation. Import a MAIN Undo with TEXT. Relay an Undo of MAIN from another fork and require
   ANY when changing author, plus ADOPT on return. Restore “private” on the fork after MAIN alone restores it.
7. Pass a two-Doc Decision with one local start, retain the complete frame for the sibling, then pass
   the second. Deliver a late Cancel and recover the older history before replay. Check both missing
   and retained originals. Run this case at K with 5b transfers.

## What the evidence establishes

The [earlier study](../research/2026-12-22-adoption-model/README.md) compares six designs. Its judge
checks v1 against ReferenceText and MoveTree. The [amendment interpreter](../../experiments/adoption-model/src/rules2.rs)
takes whole frames and resolves line views before using that judge. The [cases](../../experiments/adoption-model/src/rules2/cases.rs)
check expected texts. [Delivery](../../experiments/adoption-model/src/rules2/delivery.rs) counts every permutation
for the bounded examples. [Signed vectors](../../experiments/adoption-model/tests/rules2-vectors.txt) fix
the proposed bytes for review. Reproduction commands and limits are in the [model notes](../../experiments/adoption-model/DESIGN.md).
These are model checks. The two-store gate, real sync, fault tests and freeze still require §10 implementation.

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
