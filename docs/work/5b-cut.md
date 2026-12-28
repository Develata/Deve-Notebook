# Phase 5b: a person deletes a document's old history

- **Status:** draft 1, 2026-12-29, by Claude. Not reviewed, not signed, nothing is built.
- **From** D162, the [study](../research/2026-12-28-epoch-model/manual-cut.md) by Codex and its review by Claude (no blocker; its eight points are worked in here).
- **It replaces** the epoch protocol of [epochs-v2.md](epochs-v2.md) for the first release: no archive, no receipts, no seal over the repository.
- **It needs a new rules version** (D31), the same one as adoption or one of its own.

## 1. What a person gets

1. In a document's history: **"Delete everything before this version."** The program names the version at which it really can start, x or a little earlier, how much goes, and what is lost: older versions, undo of anything older, and the named versions in [§6](#6-names).
2. After a yes everybody goes on typing. Each device answers by itself when it is online. Until all have answered, an undo that touches the old part waits, and so does an edit that somebody made on a copy from before the start.
3. When all have answered, each device deletes. If an answer shows that the start is not safe, less is deleted, or nothing, with the reason.
4. **A device that does not come back** holds it up. The owner can remove that device (a revocation, as today). When it gets a new grant later, its old edits that still fit are taken (D163), and the others are shown there as unsent.

The text, who wrote each letter, everything after the start and all other documents stay as they are.

## 2. Definitions

Fix a repository and a document d. A *version* V is a set of admitted ops closed under all dependencies. L(o) is the past of an op o through all dependencies, R(o) through its parents only ([B5](1b-b5.md) §B). T(V) are the text ops of d in V.

- **Start.** A set C of text ops of d whose history is deleted. B(V) is the start that the last cut in V made, ∅ at first.
- **Reach.** For an `Undo` or `Revert` u, the inserts and deletes that it acts on ([undo spec](1b-undo.md)), without those in the start that u knew, B(L(u)).
- **C is safe in V** when
  1. B(V) ⊆ C ⊆ T(V), and C is closed under R,
  2. every o ∈ T(V) ∖ C has C ⊆ R(o),
  3. every control u ∈ T(V) ∖ C has reach(u) ∩ C = ∅,
  4. every op in C is on `MAIN`.

B(V) is safe in V. The safe sets of V form a chain, since by 2 each one comes before everything outside it. So for every X there is **one greatest safe C ⊆ X**, written S(X, V).

## 3. Three ops

All three are ordinary signed ops of the repository, so sync carries them and no new message is needed. The reserved kinds `0x20` to `0x22` get new meanings.

| Kind | Who | Holds | Valid, from its own past V = L(·) alone |
|---|---|---|---|
| `Ask` | a key with the right `CUT` | d, the heads of C₀ | C₀ is safe in V and larger than B(V). No other ask for d is open in V |
| `Promise` | every key that may write or read `MAIN` | the ask | The ask is in V and open. The signer has promised no other open ask for d in V |
| `Cut` | the key that asked | the ask, the heads of C, a digest of the start's text | The ask is in V and open. Either C = B(V), which only ends the ask. Or C = S(C₀, V) ≠ B(V), and **every key with a grant for `MAIN` in V has promised in V, or all its grants are revoked in V** |

An ask is *open* in V when V holds no `Cut` for it.

**Each names everything it has.** The signer puts the heads of all text ops of d that it has admitted into the dependencies of an `Ask`, a `Promise` and a `Cut`, and its host refuses with "too many forks" if they do not fit. So V = L(cut) holds everything that anybody who promised had admitted, and nobody has to send lists. **T(L(cut)) decides everything:** who has the cut has these ops, and computes C and the digest itself. A cut that does not match is refused.

**Why nobody has to be in charge.** An honest key promises one open ask at a time. Two cuts on the same start would need the promise of every member that is not revoked, for both asks. So one honest member is enough to prevent the second.

## 4. What an op meets

For a text op o of d that arrives, or is made here:

1. **No ask promised here:** as today.
2. **This device has promised the ask, and has no cut for it yet.** The ops in the past of its own promise are in. Another op is taken if C₀ ⊆ R(o) and reach(o) ∩ C₀ = ∅. Any other op waits, and is stored. When a `Cut` for the ask arrives that has it in its past, it is taken with it.
   *The device that asked does not wait:* until it signs the cut it takes everything, since all that it has goes into V.
3. **The cut c is in, and o ∉ L(c):**
   - if c ∈ L(o): C ⊆ R(o) must hold, else o is invalid (`BelowStart`). Its reach leaves out C by definition.
   - if c ∉ L(o): it is taken if C ⊆ R(o) and reach(o) ∩ C = ∅. Else it is **late:** not taken, and the sender hears so.

Rule 3 uses only o, its past and c. So all who have c and the same ops judge alike, in every order of arrival. Rule 2 never takes what rule 3 would refuse, because C ⊆ C₀, or o is in L(c).

**Late ops** stay with the device that made them. When it takes the cut, its own late edits leave the text and are shown as unsent, with what they changed. The person puts them in again or drops them. Nobody else stores them.

**One duty for hosts:** a control that is signed after a cut names the last cut of its document in its dependencies. Without it, an undo that also reaches below the start would wait for ever (review, point 1).

## 5. Ending an ask

- **Two asks at once.** Neither gets the other's promise. The key whose ask has the larger ID ends its own (a `Cut` with C = B), then promises the other.
- **The person changes their mind:** the same.
- **The device that asked is gone.** The owner revokes it. Then an ask is open only as long as nobody asks anew: a second `Ask` is valid beside the first if all grants of the first one's key are revoked in V, and a promise for it is a refusal of the first. If somebody has the first one's cut, it is in the past of their promise, comes to all with it, and counts. If nobody has it, it is void when it comes later.

**What a stuck ask costs:** undo below C₀ and edits on older copies wait. Nothing else does, and nothing is lost.

## 6. Names

A named version (`Anchor`) is of the whole repository, and is meant to last (D6). If C reaches beyond a named version of d, this version of d cannot be computed any more.

**Proposed:** the program lists these names before the yes. After the cut they still exist and still show every other document, and for d they say that its history was deleted. **Only the owner can cut across a name.** An agent and the setting stop at the oldest name that touches d. *To the owner,* [§10](#10-to-the-owner).

Refused, with the reason: a start that would take in ops of a proposal (until adoption has its rules), or the text that the folder last saved for d, if the folder still needs it to compare.

## 7. What is deleted, and what stays

After taking the cut, a device computes the start, compares the digest, writes the start and the mark in one transaction, and then deletes in slices.

**Goes, for each op of C:** its frame with the signature, and its rows in `intents`, `ops`, `history_order`, `heights`, the reaches, `delivery`.

**Stays:**
- the start: the visible letters in order, each with its original ID and its author,
- the ID of each op of C, 32 bytes, to know a repeated or a late one,
- once: the heads of C with their height and rules version, and the distinct intents of C, by which rule 4.3 finds a reach without the history,
- the three ops, all grants, the tree, the request records.

So about 32 bytes per op stay in place of 866 to 1,446, plus the text and about 20 bytes per intent. This is on paper. **Who undid what below the start is gone,** which changes the undo spec's §8. It is part of the history that the person deletes (D162).

**The file gets smaller** only when the store is compacted, which needs the store for itself. Until then the space is used again. The program offers it, and does not do it unasked.

**Repair** (D119) builds the document from the start and what follows.

**A new device,** and one that lacks something of C, gets the start from a member instead of the deleted ops. This is the one new content of sync. It checks the digest against the signed cut, and trusts the key that asked for what no longer can be checked: that these letters and authors were right.

## 8. The right

`CUT`, a new bit of a grant. The owner's own devices have it. *Proposed:* an agent has it only if the owner turns it on for that agent, and the setting of §9 gives it to that one host. Removing a silent device needs the owner's key as today, so neither an agent nor the setting can do it.

**The worst that a holder can do:** delete all history of every document up to now, on all devices. It cannot change a text or an author unnoticed, since every member computes the start itself. Copies that are offline and backups keep theirs.

## 9. Reminder and setting

- **Reminder:** when the history of one document passes 1 GB (a setting), the program says so once, with what a cut at the middle would free.
- **"Delete the older half by itself":** off. When on, the host asks for S(X, V), with X the oldest ops up to half of the stored bytes. If that is not larger than B(V), it does nothing and says why. It never crosses a name.

## 10. To the owner

1. **The right to delete** is one of its own, off for every agent until you turn it on. *Asked on 2026-12-29.*
2. **Names:** a cut by the owner can go past a named version, which then no longer shows this document. An agent and the setting stop there. *The other way:* keep a full copy of the text for each name, which keeps D6 as it is, and needs one more kind of content in the store and in sync.

## 11. What has to be shown before code

The study checked reports that travel outside the ledger. Here they are ops, so the model has to be run again in this form:

- **Equal judgement:** all who have the same ops and cuts show the same text, in every order of arrival.
- **Nothing shown is taken back** on a member that kept the rules and was not removed.
- **At most one cut** on a start, if one member that is not revoked is honest. Also with two asks at once, an asker that is gone, and a key that comes in meanwhile.
- **An end:** if all stay online and quiet, every ask ends.
- **The kept facts are enough** for rule 4.3, names, new devices, a second cut and repair.

Each rule of §§2 to 5 left out once must fail, and so must the seven faults that the study's tests did not notice.
