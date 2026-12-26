# Phase 5 draft: who may sync

- **Status:** 2026-12-27 (D149), revised after Codex's review. Unsigned, with [four questions](#questions-for-the-owner). Nothing is built. The [exchange of grants](#why-the-grants-go-first) was computed on a small model that is not in the repository.
- **For** [5-sync.md](5-sync.md) §7, on `codex/sync-delta`, which takes [three things and changes one](#what-the-session-gets).
- **From** [B5](1b-b5.md) §B, [ADR 0024](../adr/0024-remote-client-mode.md) and [S2](2-s2.md) §2.6.

## Who is a member

**A device key with at least one live grant for `MAIN`** ([question 4](#questions-for-the-owner)). A grant is live if it is admitted, no admitted revocation names it, and it has no end or its end is later than now. At the end itself it is over, as for signing (S2 §2.6).

- **One live grant is enough.** If a key has two and one ends, nothing changes.
- **Each end judges by its own ledger and clock,** after both have [exchanged what the root signed](#how-a-session-starts). A server is a device like any other.
- **Without a usable clock** only grants without an end count. **If a clock is set back,** a closed connection stays closed, but a new one is judged by the new time. Only a revocation keeps a device out for certain.
- **A grant limits writing, not reading.** Each member gets all documents, proposals and history, and no revocation takes a copy back.

## How a session starts

**1. Proof of the keys,** after ADR 0024, by both ends:

1. The listener sends its key and a random challenge.
2. The dialler sends the `RepoId`, its key, a challenge and its signature, if this is the key that it expects at that address.
3. The listener checks repository and signature, and sends its own signature, which the dialler checks.

Both sign one message, with their role, under a new domain tag. Each builds it from what it knows itself: purpose and `RepoId`; both keys and roles; both challenges, against replay; and **the channel,** against a relay in the middle. That is one of two:

- **HTTPS through a reverse proxy:** the server's origin, as in ADR 0024. The proxy sees everything, so it must be the user's own.
- **A direct connection** (question 2): 32 bytes that TLS 1.3 derives for this connection only ([RFC 9266](https://www.rfc-editor.org/rfc/rfc9266)).

**2. One grant of its own.** The dialler shows it first, then the listener. An end goes on only if it **knows** the other's key: a grant for `MAIN` in its ledger names it, live or not, or the one just shown does, and the root's signature on that is right.

**3. What the root signed.** Each gets the grants and revocations that it lacks: first a hash over the sorted IDs, then the IDs if the hashes differ, then the frames.

- **The dialler shows first.** The listener takes that in, judges, and then shows its own. If the dialler now judges otherwise than before, it adds what it had held back.
- **A key whose grants are all revoked** gets only those revocations and their past.
- **Only what the root signed is taken.** The signature is checked before anything is stored, and anything else ends the connection. What was taken stays, whatever comes next.

**4. The judgement.** Two members go on to §7's `Hello`. Else both close, and a known key hears why: over, revoked, or its grant waits for an earlier one.

### Why the grants go first

- **The set is complete in itself** (read in the code). A grant or revocation has the latest grants and revocations as parents and no other dependency (`apps/deve/src/entries.rs`, `init.rs`, `crates/deve-ledger/src/store/identity.rs`). So each arrives with its whole past.
- **The format allows more:** B5's `g7` depends on a text. Such an op of another program is left out of step 3 and comes with the ordinary transfer, if the key is a member. A revoked device never gets it. A test should hold our own builder to the rule.
- **Renewal:** two devices that were renewed apart accept each other at the first meeting.
- **Revocation:** a revoked device gets its revocation with all that this depends on. So it stops signing by S2 §2.6 as it stands, and the earlier question on waiting revocations is gone.

**Computed:** three devices, up to five ops of the root, one restore of the owner's device, 280,681 states. Two honest devices were never refused if their ledgers together had a live grant for both. By their own ledgers alone they would be in a third of these cases, and for good, unless a third device helps.

**Where it is worse.** A thief's device can show a grant that the host did not have, and hide its revocation. Without the exchange that host would have refused it as unknown or over, though any host that has the grant lets it in either way. The bounds:

- **Never by a host that has the revocations of all its grants,** and never after the end of its last grant, by the host's clock. So grants should have an end.
- **After a restore the owner's device may have forgotten a grant,** and then `revoke device` misses it. So it syncs before it grants or revokes. If a live grant turns up for a device that was revoked, `status` warns.

### First contact

The **invitation** has the root's public key and nonce, which give the `RepoId` (B5 §B.2); the new device's grant; and, if the new device dials, address and key of the first host.

- **The new device treats nobody specially.** The host shows its grant, the device takes in what the root signed, and both judge as always.
- **The host's key is in it** because a new device knows no revocations: a revoked one could answer at that address.
- **It is no secret,** but it must arrive unaltered.
- **If the connection breaks,** what came is stored, and the next one compares anew. `deve join` with the same invitation goes on with the same key and store. It refuses a store of another repository. Until the first `Done` without a gap, `status` says "joining".
- **If the host lacks a grant from before the new device's,** that one waits there, and the device tries again. The owner's device has to meet the host once.

**Missing today:** `deve join`. `init --adopt` needs the root file and a ledger.

## When a right ends

- **The session ends** when no live grant is left. Each check reads the clock, and a timer wakes an idle connection. For a revocation, the moment is the publication of the commit that admits it, also if it had waited and another op woke it.
- **Both directions close,** even inside a page. Until that moment messages may still go out, also between the commit and its publication.
- **A slice that the writer has begun** finishes, and its ops stay: B5 judges ops, not connections. Queued ones are dropped, and no acknowledgement goes out (§7).
- **A closed connection never opens again.** A new one is judged anew.
- **To renew,** the root signs a new grant. If it reaches both ends before the old one is over, the session goes on. Else it closes, and the next attempt repairs that as soon as one end has the new grant.
- **A restored host has forgotten revocations too.** It syncs with the owner's device first.

### A revoked device

- **It learns of it** at its next attempt with a host that knows. In the past of the revocation it sees names and keys of all devices that were granted before.
- **It can read and export its copy.** A host that knows the revocation gives it nothing more. Others do until they know, or until its last grant is over.
- **Its earlier edits stay valid** (B5 §B.4), and any member that has them can pass them on. No host that knows takes them from this device itself (question 3).
- **After a new grant** it delivers them with their old signatures. After a theft that grant is for a new key.

## Strangers

- **A server takes a new repository only through `deve join`, run on the server.**
- **For steps 1 and 2** a connection has one of four places kept for this, messages of at most 4 KiB, which a device's grant has to fit, and 5 seconds in all. It costs the host one signature and two checks, and stores nothing.
- **A stranger learns** the listener's key, and whether it has the repository that the stranger must name. It sees no grant. **A known key** sees the names, authors and keys in all grants, also when its own is over, but not when it is revoked.
- **A former member can store** what the root signed, and nothing else. Members can store anything, without a cap (A5). Below 256 MB of free space a host takes no more.
- **After step 2** a connection needs one of §7's six places, and gives its own back. If none is free: `Busy`. If its key has a connection already, that one is retired first, and its place passes on when its last owner releases it. If both dial at once, the one dialled by the smaller key stays.
- **Not covered:** a flood on the four places keeps members out. Limits for each address belong to the proxy or firewall. The numbers are provisional.

## What the session gets

1. **A binding:** the SHA-256 of the signed message, new for each connection. "Epochs" come with rules v2 (D31).
2. **Yes or no before each use.** Checking and handing over one message share a lock with the publication of a revocation, which never waits for the network.
3. **A notice** when the answer becomes no.

**To change in §7:** it reserves a place before the upgrade and refuses with 503. It can only do so after step 2, when it knows who is there. Compare and Transfer stay: the cut is captured after step 3, and finds those ops equal.

## What a user does first

**A second device** shows its key as a QR code. The device with the root key scans it, asks for name, rights and passphrase, and shows the invitation, which the new device scans.

**A server** prints its key with `deve join`, once HTTPS is set up. The device with the root key grants it (question 1) and shows the invitation to paste there. Then the server's address is entered on the device. Later devices get the server in their invitation.

## Questions for the owner

| # | Recommendation | Cost | Alternative |
|---|---|---|---|
| 1 | **The server's grant lets it add nothing to the notebook:** only `UNDO_OWN`, for an author that no other grant names, now or later (read in the code, not tried). It can still change its own branch aliases, which are never sent | With a folder of files (Phase 3) it needs a grant that writes | A device's grant. Whoever breaks into the server can then write, without a bound in v1 (D31) |
| 2 | **Without a proxy, hosts encrypt by themselves,** with TLS and a throwaway certificate. The proof says who is there | More than ADR 0024 decided: a TLS server in our program, a new purpose for the device key, and trials. None exists | HTTPS only. Two devices at home then need a certificate or a tunnel |
| 3 | **A revoked device delivers its earlier edits only after a new grant** | Until then they are missing, unless another member had them. Stricter than ADR 0024 for remote devices | It delivers without reading. That needs proofs stored with each edit before the revocation, and a service that settles them, as in ADR 0024 |
| 4 | **Only a grant for `MAIN` lets a key sync.** An agent that may write one proposal branch works through the host where it runs | An agent on its own machine needs a grant for `MAIN`, if only `UNDO_OWN`, to have its own copy | Every live grant. Such an agent then gets the whole notebook with its history for good |
