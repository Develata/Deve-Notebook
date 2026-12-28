# Does the first release need epochs? No, as far as this study goes

- **Status:** 2026-12-28, by Claude. The rule `Main` below was attacked in the model by Codex, whose run was cut off before its verdict. **The other claims have no independent check yet.** Nothing here changes a signed text. The owner decides.
- **Follows** the [study of the three designs](README.md) (Codex, not yet reviewed).

**Answer.**

1. **Space:** C2 saves about 6 to 10 % of the stored bytes. Writing the same rows shorter on each device saves about 25 to 42 %, loses no byte, and needs no agreement and no archive.
2. **A revoked device:** the gate that sync already has ([5-sync-authority](../../work/5-sync-authority.md)) gives the bound that C2's seal gives, under the same assumption of honest members. One case is left, a server that somebody has broken into.
3. **The undo horizon** serves only a history that is dropped.

So I recommend to take epochs out of the first release's gates, to change no rule for them, and to keep the nine constraints of [epochs-v2](../../work/epochs-v2.md), which leave the door open.

## 1. Space

[Store size](../2026-12-22-architecture-audit/store-size.md) (one run each, table bytes, no gate) gives 866 stored bytes per op for the imported trace S1 and 1,446 for the run with commands. With metadata and fragmentation it is 1,184 and 2,431.

A text row with one text parent, the grant as second dependency and `b` bytes of text, from [S1 §3](../../work/2-s1.md) and [B5 A.3](../../work/1b-b5.md). Its frame row on paper is 387 + `b`. The table shows 390.

| Table | Now | Packed on the device | What gets shorter |
|---|---|---|---|
| `dag_log` | 387 + `b` | 148 + `b` | the repository goes, document 4, one number for (rules, branch, signer, author, grant), the parent as its `seq`. `OpId`, intent and signature stay whole |
| `intents` | 113 | 56 | author and DAG |
| `ops` | 106 | 65 | DAG and branch |
| `history_order` | 73 | 44 | DAG |
| **Saved** | | **366 per row** | 42 % of 866, 25 % of 1,446 |

- **C2 saves 89,** 10 % and 6 %. On packed rows it would save only the 64 bytes of the signature less the 32 of the archive's identity.
- **Reversible:** B5 has one encoding for a body, so the numbers give back the same bytes, and `OpId` is their hash. A wrong number cannot go unnoticed. The kept signature stays.
- **What it costs:** store schema 2 (D86), and a dictionary that is primary data. A frame can then no longer be read alone, so the repair of a damaged store (D119, D138) must be thought through again. No format that devices share changes, and it can come at any time.
- **Example,** with an assumed 2,000 saved edits a day: 730,000 rows a year, 1.06 GB stored (1.77 GB with metadata and fragmentation). C2 saves 65 MB of it and packing 267 MB.
- **Not claimed:** nothing about memory or the start, for either. `requests` and `request_chunks` take 233 bytes per op, and I found no rule in S1 or S2 that ever deletes a settled one. That is a question of its own.

## 2. A revoked device

**Setting.** `D` is a set of device keys that are out of the owner's control. Every grant of each has a revocation, and none gets a new grant. `H₁ … Hₙ` are the hosts of all other keys that ever count as members from now on. `tᵢ` is the moment when `Hᵢ` has stored all these revocations. Assume:

- **(a)** a host stores foreign ops only from sync sessions, and checks at each use that the other key is a member by its own ledger;
- **(b)** each `Hᵢ` passes on only what it has stored, and signs only for its own key;
- **(c)** no store goes back to an older state.

**Claim T.** Let `Bᵢ` be the ops signed by keys in `D` that `Hᵢ` holds at `tᵢ`, and `B` the union of all `Bᵢ`. Then at every time `t ≥ tᵢ`, each op signed by a key in `D` that `Hᵢ` holds is in `B`.

**Proof (a candidate).** Suppose not, and take the first event at which some `Hᵢ` stores, after `tᵢ`, an op `x ∉ B` signed by a key in `D`. By (a) it came in a session with a member `j`. After `tᵢ` no key of `D` is a member for `Hᵢ`, so `j`'s host is one of the `H`, and by (b) it held `x` before. If it held `x` at `tⱼ`, or got it before `tⱼ` and kept it by (c), then `x ∈ Bⱼ ⊆ B`. Otherwise it stored `x` after `tⱼ`, which is an earlier event of the same kind. Both contradict the choice. ∎

**C2 gives nothing stronger here.** Its writer lemma asks that the cut contain everything that each continuing writer has been shown before it votes. A writer that was shown `x` before it knew the revocation therefore forces `x` into the cut, and it stays. Both designs keep what reached an unknowing member and stop the rest.

**Where the seal is stronger: (b) fails.** The server may write nothing itself (D153 (1)). If somebody breaks into it and also has a revoked device's key, it can pass that key's new ops on, and v1 takes them on every device until the server's grant is revoked too. Under C2 they are late after the seal.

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

## 3. The promises, one by one

| Signed | Without epochs |
|---|---|
| D6, anchors are the boundaries of compaction | Anchors stay as they are. Nothing is compacted |
| D15 (6.1), hot layer and cold archive | Not in the first release. Every device keeps everything |
| D15 (6.2), an offline device comes back | Simpler: the exact way always works, however long it was away |
| D15 (6.3), owner-sealed epochs | Not needed |
| D15 (6.1), `forget` | **Given up for now.** Text that must go needs a new repository from the current text. C2's `forget` could not call back copies either |
| D26, verifiable snapshots | Were to come later, and still can |
| D30, undo horizon | Stays empty: everything can be undone |
| D31, epochs before the first release | **Would change.** Its reason, the unbounded stolen key, is met by the gate, except for the broken server |
| ADR 0019, roadmap 5b | Would need an amendment. Adoption (D96) still needs a rules version, by itself |

## 4. The strongest case for epochs

- **Disk grows for ever.** With packing about 0.8 GB a year in the example, before fragmentation, on every device.
- **A new device loads all of it.** A signed snapshot would let it start from the text. A server that one trusts can send a snapshot without any epoch (D26), but then the device has no history of its own.
- **The broken server** with an old key.
- **`forget`** as a feature.

None of them gets harder by waiting: v1 ops need no epoch fields (D31), and every original is kept.

## 5. To the owner

1. **Take epochs out of the first release's gates?** I recommend yes. Rules version 2 then carries adoption only.
2. **Leave v1's rule for revoked grants as it is,** and let the screen for devices say what a revocation does not take back? I recommend yes.
3. **Pack the rows** when disk use asks for it, as store schema 2? I recommend yes, and nothing now.
