# Phase 5b: a person deletes a document's old history

- **Status:** draft 4, 2026-12-29, by Claude. Draft 2 failed in the model. Gemini reviewed draft 3 with four blockers, and looked again at their repair with two more. All six are worked in here, the last two without a third look. There is a proof and a random search without a failure ([note](../research/2026-12-28-epoch-model/cut-in-the-ledger.md)). **The owner agreed on 2026-12-29** to the points of [§10](#10-to-the-owner) and to end the reviews of the draft (D164, D166). The bytes of the ops and the rules version go to the owner before any code. Nothing is built.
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

- **Start.** A set C of text ops of d whose history is deleted. B(V) is the start of the cut that [counts](#which-cut-counts) in V, ∅ if there is none. Versions are finite, and hold the ops of proposals too.
- **Reach.** For an `Undo` or `Revert` u, the inserts and deletes that it acts on ([undo spec](1b-undo.md)), without those in the start that u knew, B(L(u)). Its *full* reach leaves out nothing.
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
| `Ask` | a key with the right `CUT` | d, the heads of X | X are text ops of d in V, closed under R |
| `Answer` | any key with a grant. It needs no further right, so a server that may add nothing can sign it | the ask | The ask is in V |
| `Cut` | the key that asked | the ask, and "no" or a digest of all that stays ([§7](#7-what-is-deleted-and-what-stays)) | V holds the ask and no `Cut` for it. If it is not "no", **every grant in V is answered in V,** with the two exceptions below |

- **A grant g is answered** when its key signed an `Answer` in whose past g was not revoked. For the key that asked, the `Cut` itself is the answer, in the same way.
- **Not needed** are a grant that was revoked in the past of the *ask*, and a grant that has the ask in its own past.
- **Every grant,** also one for proposals only: its key can write text of d too. A host signs for each agent key that it holds.
- **"No" only ends its own ask.** Nothing else that is said here of a cut holds for it.
- **The start of a cut** is C = S(X, V). It is not written in the cut. Everybody computes it, and nobody has to be believed. If a device comes to another digest, one of the two stores is damaged: it deletes nothing and says so.
- **Each names everything it has.** `Ask`, `Answer` and `Cut` depend on the heads of all that the signer has taken of d and of the repository's own history, and on each op of another document that names an op of d. The host refuses with "too many forks" if they do not fit. So V holds everything that anybody who answered had, and nobody sends lists.
- **Validity reads no clock.** A key whose grants have ended, and that nobody revoked, has to answer too, or the owner revokes it.
- **After a removal** the old ask can no longer be completed, since the removed grant was needed for it. The device on which the owner removes a grant asks anew at once, for each open ask that needs it.

### Which cut counts

Several asks can be open at once, and everybody may answer all of them. Their starts contain each other. In a version V **one** cut counts, and only its start:

1. Take the cuts in V that are not "no" and have all their answers.
2. A cut c′ *leaves out* another cut c if c, or an `Ask`, `Answer` or `Cut` in its past, is not in L(c′) and its grant is revoked in the past of the ask of c′. A cut *stands* if every cut that leaves it out is itself left out by one that stands. What this does not decide, does not stand.
3. Of those that stand the one whose start has the most ops counts, and of equal ones the smaller ID.

This is a function of the ops alone, and never of an earlier judgement. Members that keep the rules never see one cut leave out another that they have taken ([note](../research/2026-12-28-epoch-model/cut-in-the-ledger.md)). Point 2 is there so that all come to the same result when somebody does not. A device that has deleted a start D need not compute a smaller one, which does not count anyway. For a larger one it needs only what is left: outside of D, what an undo reaches is the same for every start inside D that its signer knew.

## 4. The rules for a device

A device is *bound* by an ask from its answer on, or from its first day if its grant has the ask in its past, until the ask is [over](#5-when-an-ask-is-over). The key that asked is not bound: all that it has goes into V.

1. **What it signs while it is bound:** no text op without all of X in its base. No undo or redo whose *full* reach touches X, also where X was deleted before. No other op that names an op of X, other than a head of X. Such a request waits.
2. **What it takes while it is bound:** everything, as today, with one exception. An op whose grant is revoked in the past of the ask waits, stored, unless it covers X and its full reach does not touch X, or it is in the past of an op by somebody who is not removed. For this it is enough that the other op is stored, even if it waits itself. An `Ask`, `Answer` or `Cut` under such a grant waits in the same way.
3. **When the cut c counts, for an op o ∉ L(c).** If several cuts with this same start stand, for an op that is not in the past of all of them:
   - A text op is taken if C ⊆ R(o), and c ∈ L(o) or its full reach does not touch C. If c ∈ L(o), its reach leaves out C by definition, and a `Revert` that names an op of C is invalid.
   - An op of any kind that names an op of C directly, other than a head of C, is not taken.
   - Everything else is taken.
   - An `Ask`, `Answer` or `Cut` is not taken if its grant is revoked in the past of the ask of *any* cut that stands and does not have it in its past.
   - What is not taken is **late,** and so is all that depends on it.
4. **After a cut c,** an undo *and a redo* name the cut that counts in their dependencies. And nothing that a device signs names an op of C, other than a head of C. A host that redoes several undos leaves out those of C and says so.
5. **A grant names what its host has taken,** the open asks with it. So a new device keeps rule 1 from its first day. The owner's key signs in a program beside the host. The program gives it to this host and to nobody else. The host takes it only if it has in its past every open ask that the host has taken, and the cut that counts, for each document, and if it keeps rules 1 and 4 in what it names. Else the host drops it, and the program signs a new one.

Rule 3 uses only o, its past and the ops of the ledger. So all who have the same ops judge alike when no ask is open, in every order of arrival. **Nothing that a member showed is taken back** if the members keep these rules: what they sign is in V, or it covers C.

**Late ops** come only from a removed device that returns, or from a program that breaks the rules, and with it from those who wrote on top of its op. They stay with the device that made them, leave the text there, and are shown as unsent with what they changed. The person puts them in again or drops them. Nobody else keeps them. A removed device whose own cut is late has deleted what the others keep. It takes the document anew from a member.

**In remote mode** a device signs its own answer. The answer goes through the outbox behind its edits and names them.

**A device that was put back to an older state** has forgotten its answer. If it then signs on the old base with the same key, that work can be late.

## 5. When an ask is over

1. Its `Cut` is there, with a start or with "no". The person who asked can end it at any time.
2. Or the cut c′ of another ask a′ is there, with all its answers, a ∈ L(c′), and some grant that a needs is revoked in L(a′) and not answered in L(c′). This covers the case that the device that asked is gone. A cut that it had still signed is in L(c′) if any member had taken it in time. If not, it is late.

If nothing is left to delete, an ask for the present start clears the old ones. It needs all answers too, and is not a "no".

**What a stuck ask costs:** undo below X, and edits on older copies, wait on the devices that have answered. Nothing else does, and nothing is lost.

## 6. Names

A named version (`Anchor`) is of the whole repository, and is meant to last (D6). If C reaches beyond a named version of d, this version of d cannot be computed any more.

**Settled (D166):** the program lists these names before the yes. After the cut they still exist and still show every other document, and for d they say that its history was deleted. **Only the owner can cut across a name.** An agent and the setting stop at the oldest name that touches d.

Refused, with the reason: a start that would take in ops of a proposal (until adoption has its rules), or the text that the folder last saved for d, if the folder still needs it to compare.

## 7. What is deleted, and what stays

After taking the cut, a device computes the start, compares the digest, writes the start and the mark in one transaction, and then deletes in slices.

**Goes, for each op of C:** its frame with the signature, and its rows in `intents`, `ops`, `history_order`, `heights`, the reaches, `delivery`.

**Stays:**
- the start: the visible letters in order, each with its original ID, its author and its grant, which gives the device's name,
- the ID of each op of C, 32 bytes, to know a repeated or a late one,
- the distinct intents of the inserts and deletes in C, author and number, 48 bytes each or about 20 with a table of authors. They tell whether a full reach touches C,
- for each head of C, and for each op of C that an op of L(c) outside of C names directly: its two heights, its rules version, and the heads of its past in the other histories. Without them a named version, a move in the tree or a grant whose past goes through C would read differently on a new device,
- the three ops, all grants, the tree, the request records.

All this follows from V, so everybody has the same, and the digest covers all of it. It answers rule 3 for every op, since a late one is known by what it names.

So about 32 bytes per op and 20 per intent stay in place of 866 to 1,446, plus the text. This is on paper. The study keeps about 100 bytes: also the dependencies, author and rules version of each op, and what each undo named. *Settled (D166):* the smaller set, since **who undid what below the start** is part of the history that the person deletes. It changes the undo spec's §8.

**The file gets smaller** only when the store is compacted, which needs the store for itself. Until then the space is used again. The program offers it, and does not do it unasked.

**A repair** builds the document from the start and what follows.

**A new device,** and one that lacks something of C, gets the start from a member instead of the deleted ops. This is the one new content of sync. It checks the digest against the signed cut, and trusts the key that asked for what no longer can be checked: that these letters and authors were right.

## 8. The right

`CUT`, a new bit of a grant. The owner's own devices have it. *Settled (D164):* an agent has it only if the owner turns it on for that agent, and the setting of §9 gives it to that one host. Removing a silent device needs the owner's key as today, so neither an agent nor the setting can do it.

**The worst that a holder can do:** delete all history of every document up to now, on all devices. With a program that breaks the rules (a "no" and a start for the same ask, or edits on an old copy after its answer) every key that may write can also make recent edits of others late, which are then shown as unsent on their devices. And a key that breaks them by passing on what it should hold back can bring down a cut that some have carried out already. These have then deleted more than the rest. It cannot change a text or an author unnoticed where the history was still there, since every member computes the start itself. A new device has to believe the start that it gets. Copies that are offline and backups keep theirs.

## 9. Reminder and setting

- **Reminder:** when the history of one document passes 1 GB (a setting), the program says so once, with what a cut at the middle would free.
- **"Delete the older half by itself":** off. When on, the host asks for S(X, V), with X the oldest ops up to half of the stored bytes. If that is not larger than B(V), it does nothing and says why. After a removal it asks anew by itself. It never crosses a name.

## 10. To the owner

1. **The right to delete** is one of its own, off for every agent until you turn it on. *Settled:* D164.
2. **Names:** a cut by the owner can go past a named version, which then no longer shows this document. An agent and the setting stop there. *Settled:* D166. *The other way* was: keep a full copy of the text for each name, which keeps D6 as it is, and needs one more kind of content in the store and in sync.
3. **Who undid what in the deleted part** goes too. Nothing later needs it. About 50 bytes stay for each op in place of 100. *Settled:* D166. *The other way* was: keep it, so that it can still be shown for text that is still there.

## 11. What is shown, and what is owed

The [note](../research/2026-12-28-epoch-model/cut-in-the-ledger.md) has the histories on which draft 2 failed, the proof and the search.

**Owed before code:**

- how a host finds the ops of other documents that name an op of d,
- how many heads an answer names in a large repository, against the limit of an op's size,
- the way of a waiting op through a server: sync has to offer what it only stores ([rule 2](#4-the-rules-for-a-device)),
- a grant that the owner signed on a device that they removed afterwards: the new key does not know the ask, and nobody waits for it,
- a crash in the middle of the deletion,
- what a device does if a program that breaks the rules makes it need what it has deleted (§8), and no other member has it any more,
- the facts of §7 with names, tree and repair, as tests against the full history.
