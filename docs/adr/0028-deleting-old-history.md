# 0028. A device deletes a document's old history from itself

- Status: Accepted (D162, D164, D166, D167, D168, 2026-12-29). The decisions are the owner's, the wording is Claude's. What two devices have to tell each other for it was signed for implementation by D184 (2027-01-02).
- Date: 2026-12-29
- Amends: ADR 0019 (sealed epochs, cold archive, named versions as boundaries). ADR 0024 where it says that nothing is reclaimed under rules v1: a host can have deleted old history, and then refuses an outbox entry that needs it. The signed statement is a further purpose of the device key.

## Context

ADR 0019 planned to reclaim history by epochs that the owner's key seals, with a cold archive and receipts. The protocol left unresolved failures in reclaim and recovery (D31). The owner wants something simpler, in the first release and by hand: a person deletes what a document's history holds before version x.

A first design for that had every device sign that it agrees before anybody deletes. The owner pointed out that Deve is peer to peer, and that its state goes forward in time as a Markov chain does: the kernel needs the present and the next op, not the past (D167). An op needs older history only if it was written on an old version, and whoever hands it over has that history.

## Decision

- **Deleting is local.** A device deletes from its own store. No op says so, nobody has to agree, and what an op means never depends on it. Two devices can start the history of a document at different versions, and still compute the same.
- **What starts it.** A person at the device. An agent has the same command, if it was turned on for this agent on this device. A setting, off by default, deletes the older half past a limit. Nothing else reclaims history.
- **When it may.** The start is one that later ops can build on, computed from the ops, at x or a little earlier. Every device that may write has signed a statement that it has that history (D168). Then no member ever has to begin anew. No clock decides. For a silent device the person waits, or the owner removes it.
- **When an old edit arrives later,** its giver brings the history that it needs, and the result is exact.
- **A device that was removed, or put back to an older state,** can lack what others have deleted. It begins the document anew. Its edits that do not fit stay on it and are shown as unsent. Only a person may put them in again (D168).
- **A named version** is lost only on the device that deleted past it. An agent and the setting do not pass one.
- **Not in the first release:** epochs sealed by the owner's key, a cold archive, receipts. A device that never deletes is the archive.

The rules are in the [spec](../work/5b-cut.md), the proof and the search in the [note](../research/2026-12-28-epoch-model/local-deletion.md).

## Consequences

- Architecture invariant 6 changes, and the concept *Epoch* becomes *Start*: where the history of one document begins on one device.
- The op format, the rights and the rules version stay. The local store gets a new schema.
- Sync carries three things more: signed statements of what a device has, the answer "deleted here", and a start with its facts.
- The facts below a start are trusted because the signatures are gone. For proof, take the document from a device with the full history (D168).
- Content that was deleted is not gone from devices that keep their history. Whoever wants it gone has to delete it on each.
- The gate of D31 stays before the first release, with a new content: a store after a deletion and one with the full history run the same further ops and give the same text, tree, authors and undo, also with a crash between any two writes, and with a different start on each device.

## Rejected

- **All devices agree first** (three signed ops, a right, a new rules version). It made a local act into one of the whole repository, held up old edits and undo while it waited, and needed rules for late ops.
- **Sealed epochs with an archive:** more kinds of ops, a role for one server, and no way that the reviews left standing.
- **An automatic rule for what may go:** even a good one can lose data that somebody wanted (D162).
- **A full copy of the text for each named version:** one more kind of content in the store and in sync (D166).
