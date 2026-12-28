# 0028. A person deletes a document's old history

- Status: Accepted (D162, D164, D166, 2026-12-29). The decisions are the owner's, the wording is Claude's. The bytes of the new ops and the new rules version still need the owner's yes before any code.
- Date: 2026-12-29
- Amends: ADR 0019 (sealed epochs, cold archive, named versions as boundaries)

## Context

ADR 0019 planned to reclaim history by epochs that the owner's key seals, with a cold archive and receipts. Four review rounds and a model found new kinds of blockers in it each time (D31). The owner wants something simpler, and wants it in the first release: a person deletes what a document's history holds before version x, by hand.

## Decision

- **What starts it.** A person asks to delete a document's history before a version. An agent has the same command, with a right of its own that is off until the owner turns it on. A setting, off by default, asks for the older half past a limit. Nothing else reclaims history.
- **All who can write answer first.** The start is deleted when every key with a grant has answered with all that it has. No clock and no lease decides. For a device that is silent, the owner waits, or removes it.
- **The start is computed from the ops alone,** so every device comes to the same one. It can be earlier than what was asked for.
- **What is deleted is gone** on every device that carries the cut out, signatures and who undid what included. The text, its authors and everything after the start stay.
- **Named versions.** Only the owner can delete past one. The name then no longer shows this document.
- **Not in the first release:** epochs sealed by the owner's key, a cold archive, receipts, and a way back for an old copy through the archive. Old edits of a device that comes back are taken if they still fit (D163), else they are shown there as unsent.

The rules are in the [spec](../work/5b-cut.md), the proof and the search in the [note](../research/2026-12-28-epoch-model/cut-in-the-ledger.md).

## Consequences

- Architecture invariant 6 changes: history is only deleted by such a cut.
- The concept *Epoch* becomes *Start*: where the history of one document begins.
- A new rules version (D31) with three ops, and a new right in a grant.
- History that was deleted by mistake can only come from a backup or a copy that was offline.
- The gate of D31 stays before the first release, with a new content: a store after a cut and a store with the full history run the same further ops and give the same text, tree, authors and undo, also with a crash between any two writes.

## Rejected

- **Sealed epochs with an archive:** more kinds of ops, a role for one server, and no way that the reviews left standing.
- **An automatic rule for what may go:** even a good one can lose data that somebody wanted (D162).
- **A full copy of the text for each named version:** one more kind of content in the store and in sync (D166).
