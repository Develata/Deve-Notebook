# Does the first release need epochs? No, as far as this study goes

> Historical record. For current scope and status see [adr/0028-deleting-old-history.md](../../adr/0028-deleting-old-history.md).

**Status, 2026-12-29:** the first recommendation, no reclaiming in the first release, was not taken: a person reclaims by hand (D162). The second was taken (D163). The third is not planned. The analysis below stands as it was.

- **Status:** 2026-12-28, by Claude. The rule `Main` below was attacked in the model by Codex, whose run was cut off before its verdict. Gemini reviewed the whole note; [what it changed](#review). Nothing here changes a signed text. The owner decides.
- **Follows** the [study of the three designs](README.md) (Codex, not yet reviewed).

**Answer.**

1. **Space:** C2 saves about 6 to 10 % of the stored bytes. Writing the same rows shorter on each device saves about 25 to 42 %, loses no byte, and needs no agreement and no archive.
2. **A revoked device:** the gate that is signed for sync ([5-sync-authority](../../work/5-sync-authority.md), not built yet) gives nearly the bound that C2's seal gives, **if every entrance from the network has it.** Remote mode has another rule today (ADR 0024) and would have to take this one. What is left are a server that somebody has broken into, and stores that went back to an older state.
3. **The undo horizon** serves only a history that is dropped.

So I recommend to take epochs out of the first release's gates, to give remote mode the gate of sync, and to keep the nine constraints of [epochs-v2](../../work/epochs-v2.md), which leave the door open.

## 1. Space

[Store size](../2026-12-22-architecture-audit/store-size.md) (one run each, table bytes, no gate) gives 866 stored bytes per op for the imported trace S1 and 1,446 for the run with commands. With metadata and fragmentation it is 1,184 and 2,431.

A text row with one text parent, the grant as second dependency and `b` bytes of text, from [S1 §3](../../work/2-s1.md) and [B5 A.3](../../work/1b-b5.md). Its frame row on paper is 387 + `b`. The table shows 390.

| Table | Now | Packed on the device | What gets shorter |
|---|---|---|---|
| `dag_log` | 387 + `b` | 148 + `b` | [below](#the-packed-row) |
| `intents` | 113 | 56 | author and DAG |
| `ops` | 106 | 65 | DAG and branch |
| `history_order` | 73 | 44 | DAG |
| **Saved** | | **366 per row** | 42 % of 866, 25 % of 1,446 |

- **C2 saves 89,** 10 % and 6 %, all of it in `dag_log`, where packing saves 239. The 127 bytes in the other three tables could be saved beside C2 as well. On packed rows C2 would save only the 64 bytes of the signature less the 32 of the archive's identity.
- **The dictionaries are not in the table.** One entry of about 150 bytes for each different (rules, branch, signer, author, grant), one for each author, and one for each DAG: a few for each device and one for each document in ordinary use, and one for each row in the worst case.

<a id="the-packed-row"></a>**The packed row,** in bytes: key 12 (document 4, `seq` 8), record version 1, kind and flags 1, dictionary number 4, intent 16, `OpId` 32, text parents a count (1 below 128, up to 5) + 8 each as `seq`, other dependencies a count likewise + 12 each as (DAG 4, `seq` 8), payload 8 + `b`, signature 64. A flag says that the grant is among the other dependencies, which costs nothing more. The repository is the store's own. A row with other edges is longer by those bytes, and shorter than today by 20 to 24 for each. Sets are sorted by their raw bytes in B5, so their order comes back too. Other kinds have a layout of their own, or stay as they are.

- **Reversible:** B5 has one encoding for a body, so the numbers give back the same bytes, and `OpId` is their hash. A wrong number cannot go unnoticed. The kept signature stays.
- **What it costs:** store schema 2 (D86), and a dictionary that is primary data. A frame can then no longer be read alone, so the repair of a damaged store (D119, D138) must be thought through again. No format that devices share changes, and it can come at any time.
- **Example,** with an assumed 2,000 saved edits a day: 730,000 rows a year, 1.06 GB stored (1.77 GB with metadata and fragmentation). C2 saves 65 MB of it and packing 267 MB.
- **Not claimed:** nothing about memory or the start, for either. `requests` and `request_chunks` take 233 bytes per op, and I found no rule in S1 or S2 that ever deletes a settled one. That is a question of its own.

## 2. A revoked device

**Setting.** `D` is a set of device keys that are out of the owner's control. Every grant of each has a revocation, and none gets a new grant. `H₁ … Hₙ` are the hosts of all other keys that ever count as members from now on. `tᵢ` is the moment when `Hᵢ` has stored all these revocations. Assume:

- **(a)** whatever way an op comes in from outside the machine, the host stores it only if the key at the other end is a member by its own ledger at that moment;
- **(b)** each `Hᵢ` passes on only what it has stored, and signs only for its own key;
- **(c)** no store goes back to an older state.

The claim speaks of runs in which every `Hᵢ` has reached its `tᵢ`, so `B` is known only when the last one has. A host that is away can go on taking such ops until then, and brings them along when it comes back.

**Claim T.** Let `Bᵢ` be the ops signed by keys in `D` that `Hᵢ` holds at `tᵢ`, and `B` the union of all `Bᵢ`. Then at every time `t ≥ tᵢ`, each op signed by a key in `D` that `Hᵢ` holds is in `B`.

**Proof (a candidate).** Suppose not. A finite run has finitely many events, ordered by what caused what. Take a first one at which some `Hᵢ` stores, after `tᵢ`, an op `x ∉ B` signed by a key in `D`. By (a) it came from a member `j`. After `tᵢ` no key of `D` is a member for `Hᵢ`, so `j`'s host is one of the `H`, and by (b) it held `x` before. If it held `x` at `tⱼ`, or got it before `tⱼ` and kept it by (c), then `x ∈ Bⱼ ⊆ B`. Otherwise it stored `x` after `tⱼ`, which is an earlier event of the same kind. Both contradict the choice. ∎

**What the texts give of the assumptions.** [5-sync-authority](../../work/5-sync-authority.md) has (a) for sync: a member is judged at each use, a revocation counts while it still waits for its past, and a session ends when it is stored. A slice that the writer has begun finishes, so `tᵢ` is the end of that slice. It is a signed text and not code yet (5-5a).

- **Remote mode has not got (a).** By ADR 0024, decision 4, a revoked device delivers the entries of its outbox, and each op that does not know the revocation is accepted, for ever (D31's "never bounded"). S2 §1.3 asks no grant of a session for signed entries (D45). Another host may also pass such an entry on without storing it, which breaks (b). For sync the owner has chosen the stricter way (D153 (4)): earlier edits come only after a new grant. **The same rule for remote mode closes this:** the service that settles an entry takes it only while the key that signed its ops is a member, whoever brings it. Nothing of it is built. The entries of the root stay exempt, and so do the user's own programs on the same machine.
- **(c) can fail** by a restored backup, or by the one commit that D119 (3) leaves open after a crash. The host then takes such ops until it meets a member that has the revocation.

**C2 against the gate.** C2's writer lemma asks that the cut contain everything that each continuing writer has been shown before it votes. A writer that was shown `x` before it knew the revocation therefore forces `x` into the cut, and it stays. So both keep what an unknowing member was shown before it learned of the revocation, and end the matter once every continuing member has learned of it.

- **The seal does more:** after it, `x` is late at every device wherever it comes from. That matters for a server that somebody has broken into and who also has a revoked device's key: the server may write nothing itself (D153 (2)), but it can pass that key's new ops on, until its own grant is revoked. It also matters for a store that went back, and for ops that a host had stored and not yet shown.
- **The gate does more:** at each host it works from the moment at which that host has the revocation, though only against the device itself and not against what another member passes on. The seal waits for all continuing writers and the owner.

**What the owner can do with `B`:** see who wrote what, and undo it. That is `UNDO_ANY`, which exists.

### The rule `Main`, a ledger rule without seals

`Main(S)` is the past, inclusive, of all ops in `S` that the root or a grant without a revocation signed. It needs no vote and also covers the broken server. Codex built it into the model with a judge of its own:

| Claim | After the attack | Evidence |
|---|---|---|
| A1 closed, the same in every order | holds | all deliveries of 3,904 small graphs, 246,784 states |
| A2 every op of a live grant stays | holds | the same, and 128 seeds × 80 steps |
| A3 the past of a revocation stays | holds, **but "what the owner had seen" is false** | a revocation of ours depends on grants only |
| A4 a revoked grant's op needs a live op above it | holds | as A1 |
| A5 a bound once all know | holds only if every live writer knows **all** revocations of the keys that work together | with one of two missing it fails in 2,840 of 5,144 cases |
| A6 any op on top takes a late one in | holds as a mechanism, but it takes its whole past and lasts only as long as that grant | histories in `tests/main_line.rs` |
| A7 leaving the rest out is an ordinary replay | holds, with the heights of the full past | as A1, and against the three v1 kernels |

These are bounded searches, not proofs. 55 tests pass on `cb8861eda`, run again by Claude.

**Its danger.** Today's revocation has only grants in its past. If a phone is revoked that wrote a note which nobody continued, the whole note leaves the main line. A cure exists: the owner's device signs an anchor over all that it holds before it revokes. But then the display depends on which of the two arrives first. So the rule is no small addition, and it buys the broken server only.

**Elsewhere:** [p2panda-auth](https://docs.rs/crate/p2panda-auth/0.7.1) goes further and by default drops a removed manager's concurrent actions with everything that depends on them. That would cost other members their own work.

*What the searches left out:* a revocation sees at most one other op, the small graphs hold inserts and anchors only, and undo, revert and moves come in the seeded runs and in single histories. The comparison with the v1 kernels is one history of 13 ops.

## 3. The promises, one by one

| Signed | Without epochs |
|---|---|
| D6, anchors are the boundaries of compaction | Anchors stay as they are. Nothing is compacted |
| D15 (6.1), hot layer and cold archive | Not in the first release. Every device keeps everything |
| D15 (6.2), an offline device comes back | The exact way, however long it was away, from any member that it reaches. The rebuilt proposal is not needed |
| D15 (6.3), owner-sealed epochs | Not needed |
| D15 (6.1), `forget` | **Given up for now.** Text that must go needs a new repository from the current text. C2's `forget` could not call back copies either |
| D26, verifiable snapshots | Were to come later, from the owner's signed manifests, and so wait for epochs |
| D30, undo horizon | Stays empty: no undo is refused for its age. Naming a version below a seal does not arise |
| D31 and D42, epochs and spike 3 before the first release | **Would change.** Of its two reasons, the unbounded key is met by the gate as above, and the growing disk stays |
| D38 with ADR 0024, a revoked device's outbox | **Would change** as above |
| D59, D86 (1), D161, ADR 0019, roadmap 5b | Their sentences on epochs, schema 2 and the order would be amended. Adoption (D96) still needs a rules version, by itself |

## 4. The strongest case for epochs

- **Disk grows for ever.** With packing about 0.8 GB a year in the example, before fragmentation, on every device.
- **A new device loads all of it.** A signed snapshot would let it start from the text. A server that one trusts can send a snapshot without any epoch (D26), but then the device has no history of its own.
- **The broken server** with an old key.
- **`forget`** as a feature.

- **Later it needs an upgrade of every device.** A program that knows only the older rules version refuses what depends on a newer one. Whoever uses Deve by then has to update all their devices, or end the grants of those they do not.

What does not get harder: v1 ops need no epoch fields (D31), and every original is kept. The work of a cold load and the memory of a start are the same with C2, so they are no reason for it (D114 (3) and the load study go on by themselves).

## 5. To the owner

1. **Take epochs out of the first release's gates?** I recommend yes. Rules version 2 then carries adoption only.
2. **A revoked device in remote mode delivers its earlier edits only after a new grant,** as in sync? I recommend yes. The cost: until then they are on that device only. v1's rule for validity stays, and the screen for devices says what a revocation does not take back.
3. **Pack the rows** when disk use asks for it, as store schema 2? I recommend yes, and nothing now.

## Review

Gemini (`gemini-helium-high`, 2026-12-28, reading only) called four points stopping, and looked at the repairs once more. What came of it:

| Finding | Here |
|---|---|
| Claim T holds for sync only. Signed entries, a begun slice and a store that went back are other ways in | Right. (a) covers every way in from the network, remote mode needs the owner's word, and the rest is named |
| "C2 gives nothing stronger" is false | Right, the sentence is gone. The two are compared above |
| An entry of a revoked key that another host passes on is one more way in (second look) | Added to the rule for remote mode |
| The packed row lacks the other dependencies | Its layout was not written down. It is now, with the same 148 |
| Signed decisions were missing, D31 has a second reason, and a later rules version needs an upgrade | Added |
