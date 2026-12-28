# Phase 5b: a device deletes a document's old history

- **Status:** draft 5, 2026-12-29, by Claude. The owner decided that deleting is local (D167) and settled the three points of [§10](#10-settled-by-the-owner) (D168, both in the [log](../research/2026-11-18-decision-log.md)). Drafts 1 to 4 had all devices agree first. They are superseded. Draft 4 is this file at `6ef4051f8`. A proof under named conditions and a random search are in the [note](../research/2026-12-28-epoch-model/local-deletion.md). Gemini reviewed it once and named seven blockers. All are worked in here, without a second look; the code gets a review of its own. Nothing is built.
- **From** D162, D164, D166, D167, D168, and [ADR 0028](../adr/0028-deleting-old-history.md).
- **No new op, no new right in a grant, no new rules version.** What an op means does not depend on who still has its past.

## 1. What a person gets

1. In a document's history: **"Delete everything before this version on this device."** The program names the version at which it can really start, x or a little earlier, how much goes, what this device then no longer shows (older versions, undo of anything older, the [named versions](#6-names)), and which devices it still waits for.
2. **Nothing changes anywhere else.** A device that is away, or whose owner refuses, keeps its full history. Everybody goes on typing, and no work waits.
3. **It can be undone while another device still has the history:** this one fetches it from there.
4. The text, who wrote each letter, everything after the start and all other documents stay as they are.

## 2. Definitions

Fix a repository, a document d and a device D. V is the set of ops that D has admitted, closed under all dependencies. L(o) is the past of an op o through all dependencies, R(o) through its parents in d only ([B5](1b-b5.md) §B), both with o itself. The *reach* of an `Undo` or `Revert` is the set of inserts and deletes that it acts on ([undo spec](1b-undo.md)). For other ops it is empty.

- **C is safe in V** when C is a set of text ops of d on `MAIN`, closed under R, and every other text op o of d in V has C ⊆ R(o) and reach(o) ∩ C = ∅.
- The empty set is safe. The safe sets of V form a chain. So for every X there is **one greatest safe C ⊆ X**, written S(X, V).
- **The start of D** is a safe set C whose ops D has deleted. In its place D keeps [a few facts](#7-what-goes-and-what-stays), above all the text at C with the ID and author of each letter. It is D's own record. It is no op, and nobody else has to agree.

Whoever has a safe start and the ops after it computes the same text as with the full history.

## 3. When a device may delete

D may delete C = S(X, V) when

1. **every device that has a grant that nobody revoked has said that it has C,** also if the grant's time is over, and
2. no op for d waits at D for something that it lacks.

It also stops before the text that the folder last saved for d, if the folder still needs it to compare.

**A statement** says of one device, which is one store: "of document d I have everything up to these heads." The device signs it, so whoever passes it on cannot change it. It is no op. Another can read it only if it has these heads, and keeps for each device the readable one that covers most.

- **It is asked for** when somebody wants to delete. The question and the answers travel with ordinary sync, also through a server.
- **Grants go before statements.** Right before it sends a statement, a device sends every grant that it has and the other lacks, also one that came during the session. If the exchange of grants was cut short, no statement is taken. So who passes on a statement also passes on every grant that its signer knew. Without this order a new device can be forgotten.
- **An agent** that works through a host needs no statement of its own: it has no store.
- **In remote mode** a device has no history. It answers when it has nothing unsent for d, with the version that it shows. An undo that it signs later while it is offline can still reach into what the others have deleted by then. It is refused, and the device says so. No text is lost by that.

**No clock decides.** For a device that is silent the person waits, or the owner removes it, as today. A removed device is not waited for.

## 4. When two devices meet

First each looks, document by document, whether it has everything that the other has deleted. The IDs of deleted ops are kept, so the comparison of 5-3 finds it.

**Both have it: ordinary sync, and it is always exact.** If D is handed an op that was written on a version before D's start, or that undoes something before it, the giver hands over its own start and the ops after it as well. D goes back to that start. It always works ([lemma 1](../research/2026-12-28-epoch-model/local-deletion.md)), since whoever has the op has the history that it needs. If the connection breaks before that, the op waits.

**One lacks something that the other has deleted.** This happens only to a device that nobody waited for:

- it was removed and has a new grant,
- its disk was put back to an older state, or its key went to another store,
- it was let in by a device that was being removed, or put back, at the same time, so that the one who deleted did not know of it.

It begins the document anew with the start and the ops of the other. Its own ops that fit go along. **What does not fit is set aside there,** with the old copy of the document, and shown as unsent with what it changed. So is an op of another document that depends on one of them. The person puts it in again or drops it. What was set aside before stays, if a device begins anew twice. It is not offered to others any more, but another device may still have it and bring it. Then it is merged exactly and leaves the list, and an edit that was put in again stands twice.

**Each lacks something that the other has deleted:** the one with the smaller key begins anew. A fixed rule, so that not both do.

**A new device** starts with the start and the ops of the member that it meets first. Until this first load is complete it writes nothing. If it breaks off, the device can begin again with anybody and has nothing to set aside.

**An op that cannot be judged from [what stays](#7-what-goes-and-what-stays)** is treated like one that was written on an old version: the giver brings the history, or it waits. Two examples are a `Revert` that names a deleted op, and a named version that names two deleted ops of d.

**A check on the way back:** the giver's start with the signed ops after it has to give D's own start, letter by letter. Otherwise D takes nothing and says which two devices differ. This finds damage. It does not find every lie: a letter that was typed and deleted again before D's start is not in it ([§8](#8-who-may-delete-and-what-can-go-wrong)).

## 5. Writing after a deletion

A new op has the start in its base, and an undo does not reach into it. Otherwise the host first fetches the older history from a device that has it. If none can be reached it refuses, and says that this device has deleted it. An agent with a base from before the start reads again, as for every stale base.

## 6. Names

A named version (`Anchor`) is of the whole repository. If the start passes one, then this device can no longer show d at that name. The name stays, shows every other document, and says for d that this device has deleted it.

The program lists these names before the yes. The person at the device decides. An agent and the setting stop at the oldest name that touches d. *This changes D166 (1),* by which only the owner could pass a name: that was for a deletion on all devices.

## 7. What goes, and what stays

D writes the start and the mark in one transaction, and then deletes in slices.

**Goes, for each op of C:** its frame with the signature, and its rows in `intents`, `ops`, `history_order`, `heights`, the reaches, `delivery`.

**Stays:**

- the start: the visible letters in order, each with its original ID, its author and its grant, which gives the device's name,
- the ID of each op of C, 32 bytes, to know a repeated one and to compare in §4,
- the distinct intents of the inserts and deletes in C, author and number, 48 bytes each or about 20 with a table of authors. They tell whether a full reach touches C,
- for each head of C, and for each op of C that an op of another history names: its two heights, its rules version, and the heads of its past in the other histories. If such an op comes later, its giver brings these facts along,
- all grants, the tree, the named versions, the request records.

So about 32 bytes per op and 20 per intent stay in place of 866 to 1,446, plus the text. This is on paper. Who undid what below the start goes too (D166).

**The file gets smaller** only when the store is compacted, which needs the store for itself. Until then the space is used again. The program offers it, and does not do it unasked.

## 8. Who may delete, and what can go wrong

**A person at the device.** An agent only if it was turned on for this agent on this device. It is off (D164). It is a setting of the host, and no right in a grant.

**The worst:**

| Who | What can happen |
|---|---|
| An agent with the setting | This device loses old history. The others still have theirs |
| A member that states what it does not have | Edits on old versions can be set aside later: its own, and those of a device that had its first load from it |
| A member that gives a false start | Whoever takes it believes the letters and authors below that start: a new device all of them, one that goes back only letters that had been deleted before its own start |
| A member that does not answer | Nothing is deleted in d until it answers or the owner removes it |
| A member that sends an op for d that never becomes complete | Nothing is deleted in d. The program names the op and who sent it |
| Everybody deletes | The history is gone, as was asked |

A device that never deletes is the archive. A server can be that, and does not have to.

## 9. Reminder and setting

- **Reminder:** when the history of one document passes 1 GB on this device (a setting), the program says so once, with what a deletion at the middle would free.
- **"Delete the older half by itself":** off. When on, the host does §3 with X the oldest ops up to half of the stored bytes, and never past a name.

## 10. Settled by the owner

D168, as they stand here. The other way is kept for the reason.

1. **Statements are signed.** Without a signature whoever passes them on could make a device delete too early, and then edits of a third one would be set aside. *Cost:* one signature for each device and question, and a new purpose of the device key. Its bytes go to the owner before code.
2. **What lies below a start is believed.** The signatures there are deleted, so a member that lies could give a new device false letters, or put them under another person's name. *The other way:* compare with a second member. That costs a second connection, and with only two devices there is none. Whoever wants proof takes the document from a device that has the full history.
3. **What does not fit is put in again by a person, not by itself.** *The other way:* the program applies it to the present text and shows where it was unsure. That is quicker and can put text in the wrong place.

**Sync has to carry three new things** before the first release: the question with its statements, the answer "deleted here", and a start with its facts. They extend the messages of 5-2 and change none.

## 11. Owed before code

- That a safe start replays like the full history, with undo. It was tried in the [study](../research/2026-12-28-epoch-model/manual-cut.md) with `deve-crdt`, and the argument for undo was not reviewed on its own.
- How a host finds the ops of other documents that name an op of d.
- A start of 16 MiB of text in pages, and a break between two of them. Going back when the history is large.
- A crash between any two writes.
- The facts of §7 with names, tree and repair, as tests against the full history.
