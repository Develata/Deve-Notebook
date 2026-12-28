# Phase 5: who may sync

- **Status:** 2026-12-27, revised after two reviews by Codex, and signed with [four answers](#decided) (D153). D154 amends step 3's time and settles the direct connection. Nothing is built.
- **For** [5-sync.md](5-sync.md) §7, in the same directory. **From** [B5](1b-b5.md) §B, [ADR 0024](../adr/0024-remote-client-mode.md), [S2](2-s2.md) §2.6.

## Who is a member

**A device key with at least one live grant for `MAIN`** ([point 4](#decided)): admitted, without an end or `now < end`, and named by no revocation.

- **Here a revocation signed by the root counts as soon as the host has it,** also while it waits for its past. One that the ledger rejected does not count. Signing stays with S2 §2.6.
- **Each end judges by its own ledger and clock.** Without a clock only grants without an end count. A clock set back lets an ended one in again.
- **A member gets everything,** and no revocation takes a copy back.

## How a session starts

**1. Proof of the keys,** after ADR 0024. The listener sends its key and a challenge. If the dialler expects this key there, it sends `RepoId`, its key, a challenge and its signature. The listener checks them and signs too.

Both sign purpose, `RepoId`, keys, roles, challenges and **the channel:** the server's origin (HTTPS through the user's own proxy), or 32 bytes that TLS 1.3 derives for one direct connection ([RFC 9266](https://www.rfc-editor.org/rfc/rfc9266), [point 2](#decided)).

**On a direct connection the listener makes the key of the connection itself** (D154), apart from the device key, and the dialler accepts any. Who the listener is, the proof says. This holds only with TLS 1.3 alone, without early data and without resumption, if the dialler checks the handshake's signature with the key that it was shown, and if both ends derive the 32 bytes from this connection. An end refuses a peer that shows its own device key.

**2. Its own live grants,** all of them, first the dialler's: at most 64 KiB, those that end last first. (A device with more can still be refused, if the other end lacks the rest.) The listener shows its own only to a key that it **trusts.** That is a member, or one with a grant that would be live, but still waits for its past or was just shown, signed by the root.

**3. What the root signed.** Each end offers grants and revocations, waiting ones too: a hash of the sorted IDs, then the IDs. The other asks for those it lacks.

- **To a key that it trusts:** all.
- **To another that an admitted grant names:** the revocations of that key's grants, with what the root signed of their past.
- **To a stranger:** nothing. It closes.

**What comes is stored whole or not at all:** collected in memory, then one transaction, at most 256 ops and 4 MiB (`deliver_batch`). Above that, several, with all revocations first. So a break never leaves a member with a grant whose revocation the other end had. It can leave a device with its own revocation and not yet the past, and that device signs on until the next exchange.

**4. The judgement.** Each asks its ledger whether the other is a member, and whether it has a live grant itself, which may still wait for its past. If all say yes, §7's `Hello` follows. Else both close, and a known key hears why.

### Why the grants go first

- **Devices that were renewed apart** accept each other at the first meeting, also if each knows only of the other's revocation.
- **A revoked device** gets its revocation with all that this needs, and stops signing. It lets nobody in.
- **Precondition: only our program signs with the root key.** Then grants and revocations depend only on earlier ones (read in `entries.rs`, `init.rs`, `store/identity.rs`). The format allows one over a text (B5's `g7`), and ours would build on it. Then a later revocation still ends sessions, but **the device signs on** until it has that text, and a later grant works only with hosts that have it.

**Computed** on a small model, not in the repository (three devices, five to seven ops, one restore, breaks between the two directions). Two honest devices were never refused if they had a live grant for both between them, except where one waited for a text. With one grant shown, with admitted revocations only, or stored in parts, it fails.

**Worse than without the exchange in two cases,** both until the thief's last grant ends by a right clock. So devices get grants with an end. The owner's first one has none.

- **A thief shows a grant that the host did not have,** and hides its revocation. A restored host that has the grant lets it in either way, so it syncs with the owner's device first.
- **The owner's device missed a grant when it revoked,** after a restore, or because another copy of the root key made it. Syncing first lowers the risk and does not exclude it. `revoke device` lists those it sees afterwards (S2 §6.2), and `status` warns of later ones. An owner's device without a live grant makes itself one.

### First contact

The new device shows its key, a server by `deve join` (to be built), the only way to give it a repository. The owner's device takes it, asks for name, rights and passphrase, and shows the **invitation:** the root's public key and nonce (B5 §B.2), the new device's grant, and the first host's address and key, if the device dials.

- **Both judge as always.** The host's key is there because a revoked device could answer.
- **The invitation is no secret,** but must arrive unaltered.
- **After a break** `deve join` goes on with the same key, store and invitation, and offers its grant again. It has joined when it has confirmed the host's whole cut: its own `Done`, without a gap.
- **If the host lacks an earlier grant,** the new one waits there until the owner's device has met that host.

## When a right ends

- **The session ends** when no live grant is left, for either end: at the grant's end, or when the commit that stores the revocation is published. Both directions close, even inside a page.
- **Until then messages may go out.** A slice that the writer has begun finishes, and its ops stay. Queued ones are dropped, without an acknowledgement (§7).
- **A new grant** that reaches both ends in time keeps the session open.
- **A revoked device** can read its copy. Its earlier edits stay valid (B5 §B.4), and other members can pass them on. Hosts that know do not take them from the device ([point 3](#decided)).

## What others learn, store and cost

- **A stranger learns** the listener's key, and whether it has the repository asked for. It can store nothing.
- **Whoever poses as the listener on a direct connection** learns `RepoId` and the dialler's key, and keeps its signature: this device wanted to reach this listener for this repository. The proof fails there, and nothing else is sent (D154).
- **A former member** learns the revocations of its grants, with names, keys and rights in the grants before them. If a member dials it, it also sees that member's live grants, which can be newer. It can store only what the root signed.
- **Members** can store anything, down to 256 MB of free space (A5).
- **Steps 1 and 2** cost 5 seconds, one signature and two checks at most. The first grant that the root did not sign ends them. Step 3 has 30 seconds. After them no further batch goes to the writer. One that the writer has begun is finished and stays, and so do those before it (D154; provisional numbers).

## What §7 has to provide

1. **Places and memory for steps 1 to 3:** four places of 64 KiB (provisional). What step 3 collects stays in that place. Above 64 KiB it takes both receive places of §7, which are 4 MiB together, one exchange at a time.
2. **Its own place after step 4,** else `Busy`. An older connection of the same key is retired first, and its place passes on when its last slice is through. If both dial at once, the smaller key's stays.
3. **The cut after step 4,** with `Hello` and the watch before it, as now.

It gets a **binding** (SHA-256 of the signed message), **yes or no before each use** (a revocation that waits is in no index today, so this needs one), under one lock with the publication of a revocation, and **a notice** when the answer becomes no.

## Decided

By the owner, D153.

| # | Answer | Cost | Not taken |
|---|---|---|---|
| 1 | **The server's grant lets it add nothing:** only `UNDO_OWN`, for an author that no other grant ever names (read, not tried). It can still change its own branch aliases, which are never sent | With a folder of files it needs a grant that writes | A device's grant. Whoever breaks in can then write |
| 2 | **Without a proxy, hosts encrypt by themselves,** with TLS | A TLS server, and trials. Both ways need a new purpose for the device key | HTTPS only. Devices at home then need a certificate or a tunnel |
| 3 | **A revoked device delivers its earlier edits only after a new grant** | Until then they can be missing. Stricter than ADR 0024 | It delivers without reading. That needs ADR 0024's stored proofs, its deduplication, and the one service that settles |
| 4 | **Only a grant for `MAIN` lets a key sync.** An agent with one proposal branch works through its host | On a machine of its own it needs a grant for `MAIN`, if only `UNDO_OWN`, and so has the whole history for good. That grant must name the same author, or its commands have none. Every member sees the names, keys and rights of all devices | Every live grant. Such an agent then has the whole history too |
