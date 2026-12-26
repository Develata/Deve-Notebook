# Phase 5 draft: who may sync

- **Status:** 2026-12-27, revised after Codex's review. Unsigned, with [four questions](#questions-for-the-owner). Nothing is built.
- **For** [5-sync.md](5-sync.md) §7, on `codex/sync-delta`. **From** [B5](1b-b5.md) §B, [ADR 0024](../adr/0024-remote-client-mode.md), [S2](2-s2.md) §2.6.

## Who is a member

**A device key with at least one live grant for `MAIN`** (question 4): admitted, not revoked by an admitted op, and without an end or `now < end`, as for signing.

- **Each end judges by its own ledger and clock.** Without a clock only grants without an end count. A clock set back lets an ended one in again.
- **A member gets everything,** and no revocation takes a copy back.

## How a session starts

**1. Proof of the keys,** after ADR 0024. The listener sends its key and a challenge. If the dialler expects this key there, it sends `RepoId`, its key, a challenge and its signature. The listener checks them and signs too.

Both sign purpose, `RepoId`, keys, roles, challenges and **the channel:** the server's origin (HTTPS through the user's own proxy), or 32 bytes that TLS 1.3 derives for one direct connection ([RFC 9266](https://www.rfc-editor.org/rfc/rfc9266), question 2).

**2. One grant of its own,** first the dialler's. An end goes on only if it **knows** the other's key: a grant for `MAIN`, live or not, names it, in the ledger or just shown and signed by the root.

**3. What the root signed.** Each gets the admitted grants and revocations that it lacks: a hash of the sorted IDs, then the IDs, then the frames.

- **The dialler shows first.** The listener takes that in, judges, and shows its own. If the dialler then judges otherwise, it adds what it held back.
- **A key whose grants are all revoked** gets only those revocations with their past.
- **Only what the root signed is taken,** and it stays.

**4. The judgement.** Two members go on to §7's `Hello`. Else both close, and a known key hears why.

### Why the grants go first

- **The set is complete in itself** (read in `entries.rs`, `init.rs`, `store/identity.rs`): our grants and revocations depend only on earlier ones.
- **The format allows more:** B5's `g7` depends on a text. Such ops, and all that build on them, are left out of step 3. So our program must not build on one.
- **Devices that were renewed apart** accept each other at the first meeting. **A revoked device** gets its revocation with all that this needs, and stops signing by S2 §2.6 as it stands.

**Computed** on a small model, not in the repository (three devices, five ops of the root, one restore): two honest devices were never refused if they had a live grant for both between them. Without the exchange they are in a third of these cases.

**Worse in two cases,** both until the thief's last grant ends. So grants should have an end.

- **A thief shows a grant that the host did not have,** and hides its revocation. One that has the grant lets it in either way.
- **The owner's device was restored, and `revoke device` missed a forgotten grant.** So it syncs before it grants or revokes, and `status` warns if a live grant turns up for a revoked device.

### First contact

The new device shows its key, a server by `deve join` (to be built), the only way to give it a repository. The owner's device takes the key, asks for name, rights and passphrase, and shows the **invitation.** That has the root's public key and nonce (B5 §B.2), the new device's grant, and the first host's address and key, if the device dials.

- **No key is trusted specially.** The host shows its grant, and both judge as always. Its key is there because a revoked device could answer.
- **The invitation is no secret,** but must arrive unaltered.
- **After a break** `deve join` goes on with the same key and store, "joining" until the first full `Done`.
- **If the host lacks an earlier grant,** the new one waits there until the owner's device has met that host.

## When a right ends

- **The session ends** when no live grant is left: at the grant's end, or when the commit that admits the revocation is published, also if another op woke it. Both directions close, even inside a page. A new connection is judged anew.
- **Until then messages may go out.** A slice that the writer has begun finishes, and its ops stay. Queued ones are dropped, without an acknowledgement (§7).
- **A new grant** that reaches both ends in time keeps the session open.
- **A restored host** has forgotten revocations, and syncs with the owner's device first.

**A revoked device:**

- **It can read its copy.** Hosts that know give it nothing more, but the revocation's past names the devices granted before.
- **Its earlier edits stay valid** (B5 §B.4), and other members can pass them on. Hosts that know do not take them from the device (question 3).

## Strangers

- **Steps 1 and 2** use one of four places, messages of at most 4 KiB, 5 seconds in all, one signature and two checks, and store nothing (provisional numbers).
- **A stranger learns** the listener's key, and whether it has the repository asked for. A known key that is not revoked sees all grants, with names and keys.
- **A former member can store** only what the root signed; members anything, down to 256 MB of free space (A5).
- **After step 2** a connection needs one of §7's six places, else `Busy`. An older connection of the same key is retired first, and its place passes on. If both dial at once, the smaller key's stays.

## What the session gets

1. **A binding:** the SHA-256 of the signed message.
2. **Yes or no before each use,** under one lock with the publication of a revocation.
3. **A notice** when the answer becomes no.

**§7 changes in one point:** it takes its place after step 2, not before the upgrade. It captures its cut after step 3.

## Questions for the owner

| # | Recommendation | Cost | Alternative |
|---|---|---|---|
| 1 | **The server's grant lets it add nothing:** only `UNDO_OWN`, for an author that no other grant ever names (read, not tried). It can still change its own branch aliases, which are never sent | With a folder of files it needs a grant that writes | A device's grant. Whoever breaks in can then write |
| 2 | **Without a proxy, hosts encrypt by themselves,** with TLS | Beyond ADR 0024: a TLS server, a new purpose for the device key, trials | HTTPS only. Devices at home then need a certificate or a tunnel |
| 3 | **A revoked device delivers its earlier edits only after a new grant** | Until then they can be missing. Stricter than ADR 0024 | It delivers without reading, with proofs stored before the revocation |
| 4 | **Only a grant for `MAIN` lets a key sync.** An agent with one proposal branch works through its host | On a machine of its own it needs a grant for `MAIN`, if only `UNDO_OWN` | Every live grant. Such an agent then has the whole history for good |
