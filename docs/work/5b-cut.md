# Phase 5b: a person deletes a document's old history

- **Status:** draft 3, 2026-12-29, by Claude. Draft 2 failed in the model. Draft 3 has a proof and a random search without a failure ([note](../research/2026-12-28-epoch-model/cut-in-the-ledger.md)), and no review by the other model family yet. Not signed, nothing is built.
- **From** D162, the [study](../research/2026-12-28-epoch-model/manual-cut.md) by Codex and its review by Claude (no blocker; its eight points are worked in here).
- **It replaces** the epoch protocol of [epochs-v2.md](epochs-v2.md) for the first release: no archive, no receipts, no seal over the repository.
- **It needs a new rules version** (D31), the same one as adoption or one of its own.

## 1. What a person gets

1. In a document's history: **"Delete everything before this version."** The program names the version at which it really can start, x or a little earlier, how much goes, and what is lost: older versions, undo of anything older, and the named versions in [§6](#6-names).
2. After a yes everybody goes on typing. Each device answers by itself when it is online. From its answer until the end, a device makes no undo that touches the old part, and no edit on a copy from before the start. It still takes such work from the others.
3. When all have answered, each device deletes. If an answer shows that the start is not safe, less is deleted, or nothing, with the reason.
4. **A device that does not come back** holds it up. The owner can remove that device (a revocation, as today), and the program asks the others once more. When it gets a new grant later, its old edits that still fit are taken (D163), and the others are shown there as unsent.

The text, who wrote each letter, everything after the start and all other documents stay as they are.

## 2. Definitions

Fix a repository and a document d. A *version* V is a set of admitted ops closed under all dependencies. L(o) is the past of an op o through all dependencies, R(o) through its parents only ([B5](1b-b5.md) §B). T(V) are the text ops of d in V.

- **Start.** A set C of text ops of d whose history is deleted. B(V) is the largest start that a cut in V made, ∅ at first.
- **Reach.** For an `Undo` or `Revert` u, the inserts and deletes that it acts on ([undo spec](1b-undo.md)), without those in the start that u knew, B(L(u)).
- **C is safe in V** when
  1. C ⊆ T(V), and C is closed under R,
  2. every o ∈ T(V) ∖ C has C ⊆ R(o),
  3. every control u ∈ T(V) ∖ C has reach(u) ∩ C = ∅,
  4. every op in C is on `MAIN`.

The empty set is safe. The safe sets of V form a chain, since by 2 each one comes before everything outside it. So for every X there is **one greatest safe C ⊆ X**, written S(X, V).

## 3. Three ops

All three are ordinary signed ops of the repository, so sync carries them and no new message is needed. The reserved kinds `0x20` to `0x22` get new meanings.

| Kind | Who | Holds | Valid, from its own past V = L(·) alone |
|---|---|---|---|
| `Ask` | a key with the right `CUT` | d, the heads of X | X is safe in V, and B(V) ⊆ X |
| `Answer` | any key with a grant for `MAIN`. It needs no further right, so a server that may add nothing can sign it | the ask | The ask is in V |
| `Cut` | the key that asked | the ask, and "no" or the heads of C with a digest of all that stays ([§7](#7-what-is-deleted-and-what-stays)) | V holds the ask and no `Cut` for it. If it is not "no": C = S(X, V), and **every grant for `MAIN` in V is answered in V,** with the two exceptions below |

- **A grant g is answered** when its key signed an `Answer` in whose past g was not revoked. For the key that asked, the `Cut` itself is the answer.
- **Not needed** are a grant that was revoked in the past of the *ask*, and a grant that has the ask in its own past.
- **Each names everything it has.** `Ask`, `Answer` and `Cut` depend on the heads of all that the signer has taken of d and of the repository's own history. The host refuses with "too many forks" if they do not fit. So V holds everything that anybody who answered had, and nobody sends lists. Who has the cut has V, and computes C and the digest itself. A cut that does not match is refused.
- **Validity reads no clock.** A key whose grants have ended, and that nobody revoked, has to answer too, or the owner revokes it.
- **Several asks at once** need no order between them. Everybody may answer all of them, and their starts contain each other. The largest counts. A cut whose start lies in one that is already there deletes nothing. It is not computed again, since the ops for that are gone.
- **After a removal the program asks anew.** The old ask can no longer be completed, since the removed grant was needed for it.

## 4. The rules for a device

A device is *bound* by an ask from its answer on, or from its first day if its grant has the ask in its past, until the ask is [over](#5-when-an-ask-is-over). The key that asked is not bound: all that it has goes into V.

1. **What it signs while it is bound:** no text op without all of X in its base, no undo or redo that reaches into X, no name for a version of d without all of X. Such a request waits.
2. **What it takes while it is bound:** everything, as today, with one exception. An op whose grant is revoked in the past of the ask waits, stored, unless it covers X and does not reach into it, or is in the past of an op by somebody who is not removed. For this it is enough that the other op is stored, even if it waits itself. An `Ask`, `Answer` or `Cut` under such a grant waits in the same way.
3. **When the cut c is there, for an op o ∉ L(c):**
   - if c ∈ L(o): C ⊆ R(o) must hold, and a `Revert` names no op of C, else o is invalid (`BelowStart`). Its reach leaves out C by definition.
   - if c ∉ L(o): it is taken if C ⊆ R(o) and reach(o) ∩ C = ∅. Else it is **late.** So is an `Ask`, `Answer` or `Cut` whose grant is revoked in the past of the ask.
4. **An undo that is signed after a cut names the last cut** of its document in its dependencies. Without it, an undo that also reaches below the start would be late. A host that redoes several undos leaves out those of C and says so.
5. **A grant names what its host has taken,** the open asks with it. So a new device keeps rule 1 from its first day.

Rule 3 uses only o, its past and c. So all who have the same ops judge alike, in every order of arrival. **Nothing that a member showed is taken back** if the members keep these rules: what they sign is in V, or it covers X and with it C.

**Late ops** come only from a removed device that returns, or from a program that breaks the rules. They stay with the device that made them, leave the text there, and are shown as unsent with what they changed. The person puts them in again or drops them. Nobody else keeps them.

**In remote mode** a device signs its own answer. The answer goes through the outbox behind its edits and names them.

**A device that was put back to an older state** has forgotten its answer. If it then signs on the old base with the same key, that work can be late.

## 5. When an ask is over

1. Its `Cut` is there, with a start or with "no". The person who asked can end it at any time.
2. Or the cut c′ of another ask a′ is there, a ∈ L(c′), and some grant that a needs is revoked in L(a′) and not answered in L(c′). This covers the case that the device that asked is gone. A cut that it had still signed is in L(c′) if any member had taken it in time. If not, it is late.

If nothing is left to delete, an ask for the present start clears the old ones.

**What a stuck ask costs:** undo below X, and edits on older copies, wait on the devices that have answered. Nothing else does, and nothing is lost.

## 6. Names

A named version (`Anchor`) is of the whole repository, and is meant to last (D6). If C reaches beyond a named version of d, this version of d cannot be computed any more.

**Proposed:** the program lists these names before the yes. After the cut they still exist and still show every other document, and for d they say that its history was deleted. **Only the owner can cut across a name.** An agent and the setting stop at the oldest name that touches d. *To the owner,* [§10](#10-to-the-owner).

Refused, with the reason: a start that would take in ops of a proposal (until adoption has its rules), or the text that the folder last saved for d, if the folder still needs it to compare.

## 7. What is deleted, and what stays

After taking the cut, a device computes the start, compares the digest, writes the start and the mark in one transaction, and then deletes in slices.

**Goes, for each op of C:** its frame with the signature, and its rows in `intents`, `ops`, `history_order`, `heights`, the reaches, `delivery`.

**Stays:**
- the start: the visible letters in order, each with its original ID and its author,
- the list of all ops of C, by height and then by ID: 32 bytes for each ID, and a number for its intent. The intents stand once in a table, author and number, about 20 bytes each. The list tells a repeated op and a late one. Every smaller start is a *beginning* of the list, since each op outside of it is higher than all in it. So the list also answers what an undo reaches that knows an earlier cut, or one that arrived later than this,
- the heads of C with their height and rules version,
- for each op of C that an op of L(c) outside of C names directly: its height, and the heads of its past in the other histories. Without them a named version, a move in the tree or a grant whose past goes through C would read differently on a new device,
- the three ops, all grants, the tree, the request records.

All this follows from V, so everybody has the same, and the digest covers all of it. An op that names a member of C and is not covered by these rows is refused.

So about 36 bytes per op and 20 per intent stay in place of 866 to 1,446, plus the text. This is on paper. The study keeps about 100 bytes: also the dependencies, author and rules version of each op, and what each undo named. *Proposed:* the smaller set, since **who undid what below the start** is part of the history that the person deletes. It changes the undo spec's §8. *To the owner,* [§10](#10-to-the-owner).

**The file gets smaller** only when the store is compacted, which needs the store for itself. Until then the space is used again. The program offers it, and does not do it unasked.

**Repair** (D119) builds the document from the start and what follows.

**A new device,** and one that lacks something of C, gets the start from a member instead of the deleted ops. This is the one new content of sync. It checks the digest against the signed cut, and trusts the key that asked for what no longer can be checked: that these letters and authors were right.

## 8. The right

`CUT`, a new bit of a grant. The owner's own devices have it. *Proposed:* an agent has it only if the owner turns it on for that agent, and the setting of §9 gives it to that one host. Removing a silent device needs the owner's key as today, so neither an agent nor the setting can do it.

**The worst that a holder can do:** delete all history of every document up to now, on all devices. With a program that breaks the rules (a "no" and a start for the same ask) it can also make recent edits of others late, which are then shown as unsent on their devices. It cannot change a text or an author unnoticed, since every member computes the start itself. Copies that are offline and backups keep theirs.

## 9. Reminder and setting

- **Reminder:** when the history of one document passes 1 GB (a setting), the program says so once, with what a cut at the middle would free.
- **"Delete the older half by itself":** off. When on, the host asks for S(X, V), with X the oldest ops up to half of the stored bytes. If that is not larger than B(V), it does nothing and says why. After a removal it asks anew by itself. It never crosses a name.

## 10. To the owner

1. **The right to delete** is one of its own, off for every agent until you turn it on. *Settled:* D164.
2. **Names:** a cut by the owner can go past a named version, which then no longer shows this document. An agent and the setting stop there. *The other way:* keep a full copy of the text for each name, which keeps D6 as it is, and needs one more kind of content in the store and in sync.
3. **Who undid what in the deleted part** goes too. Nothing later needs it. About 55 bytes stay for each op in place of 100. *The other way:* keep it, so that it can still be shown for text that is still there.

## 11. What is shown, and what is owed

The [note](../research/2026-12-28-epoch-model/cut-in-the-ledger.md) has the histories on which draft 2 failed, the proof and the search.

**Owed before code:**

- a review by the other model family,
- whether a text op of another document can name an op of d. If it can, the answers have to name those heads too,
- how many heads an answer names in a large repository, against the limit of an op's size,
- the way of a waiting op through a server: sync has to offer what it only stores ([rule 2](#4-the-rules-for-a-device)),
- a grant that the owner signed on a device that they removed afterwards: the new key does not know the ask, and nobody waits for it,
- the rows of §7 with names, tree and repair, as tests against the full history.
