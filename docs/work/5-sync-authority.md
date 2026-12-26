# Phase 5 draft: who may sync

- **Status:** 2026-12-27 (D149). Unsigned, with [four questions](#questions-for-the-owner). Nothing is built or tried.
- **For** [5-sync.md](5-sync.md) §7, on `codex/sync-delta`, which takes [three things](#what-the-session-gets).
- **From** [B5](1b-b5.md) §B, [ADR 0024](../adr/0024-remote-client-mode.md) and [S2](2-s2.md) §2.6.

## Who is a member

**A device key with a live grant:** admitted, not revoked, and not past its end by the host's clock, as for signing (S2 §2.6).

- **Each end judges the other by its own ledger alone.** A server is a device like any other.
- **A grant limits writing, not reading.** Each member, the server too, gets all documents, proposals and history.
- **To renew,** the root signs a new grant for the key before the old one ends. The session goes on.

### First contact

A new device's ledger is empty. So it gets an **invitation** (B5 §B.2): the root's public key and nonce, which give the `RepoId`; the key of the first host to talk to; and its address, if the new device dials.

- **That one key counts as a member** until the first comparison is complete. Then only the ledger counts.
- **The invitation is no secret,** but it must arrive unaltered.
- **The host that is called must have the new device's grant.** Until then the device tries again. It cannot show the grant itself, since that host could lack its revocation too.

**Missing today:** `deve join`, which makes a device key, the pin and an empty store. `init --adopt` needs the root file and a ledger.

## How a session starts

ADR 0024's session proof, made by both ends:

1. The listener sends its key and a random challenge.
2. The dialler checks that this key is a member. It sends the `RepoId`, its key, a challenge and its signature.
3. The listener checks repository, member and signature, and sends its own signature.
4. The dialler checks that. Then comes `Hello`.

**Both sign one message,** with their role, under a new domain tag. Each builds it from what it knows itself:

- **purpose and `RepoId`,** against use elsewhere;
- **both keys and roles,** against passing one end's proof off as the other's;
- **both challenges,** against replay: a recorded signature answers an old challenge;
- **the channel,** against a relay in the middle.

**The channel** is one of two:

- **HTTPS through a reverse proxy:** the server's origin, as in ADR 0024. The proxy sees everything, so it must be the user's own.
- **A direct connection** (question 2): 32 bytes that TLS 1.3 derives for this connection only ([RFC 9266](https://www.rfc-editor.org/rfc/rfc9266)). A relay has two such values.

**A failed step 3 always gets the same answer,** so strangers learn nothing. Only a former member that proved its key is told that its grant has ended, or gets the signed revocation.

## When a right ends

- **The session ends** when the commit that admits the revocation is published, or at the grant's end. Both directions close, even inside a page.
- **What was sent** may still arrive. Recorded ops stay, and a running transaction may commit: B5 judges ops, not sessions.
- **Nothing more goes out,** not even older history.
- **Other members go on** until the revocation reaches them, without a bound in v1.
- **After a restore** a host has forgotten later grants and revocations. It first syncs with the owner's device, whose key `deve join` can name again.

### A revoked device

- **It can read and export its copy,** and gets nothing new.
- **Its earlier edits stay valid:** an op is refused only if the revocation is in its past (B5 §B.4). But no host takes them from this device (question 3). They stay in its ledger.
- **After a new grant** it delivers them with their old signatures. After a theft that grant is for a new key.

## Strangers

- **A server takes a new repository only through `deve join`, run on the server,** never through a message.
- **Before its proof** a connection has one of four places kept for this, messages of at most 4 KiB, and 5 seconds in all. It writes nothing and takes no place of §7.
- **After it** a key has one connection for each repository. A newer one replaces the older. If both dial at once, the one dialled by the smaller key stays.
- **Only members can make a host store anything,** without a cap (A5). Below 256 MB of free space it takes no more.
- **Not covered:** a flood on the four places keeps members out. Limits for each address belong to the proxy or firewall. The numbers are provisional.

## What the session gets

1. **A binding:** the SHA-256 of the signed message, new for each connection. The draft's "epochs" are undefined in v1.
2. **Yes or no before each use:** a flag in memory. Checking it and handing over one message share a lock with the publication of a revocation, which never waits for the network.
3. **A notice** when the flag falls. It never rises again.

## What a user does first

**A second device:**

1. **New device:** choose "Join a notebook". It shows its key, as a QR code and text.
2. **Device with the root key:** scan it, compare the text, choose name and rights, enter the passphrase. It shows the invitation.
3. **New device:** scan the invitation. Leave both on until it is up to date.

**A server:**

1. **Server:** set up HTTPS and run `deve join`, which prints its key.
2. **Device with the root key:** grant that key (question 1). It shows the invitation.
3. **Server:** paste the invitation. Then enter the server's address on the device.

Later devices join as above, with the server in the invitation. If it has accounts, ADR 0024's enrolment can replace the scan.

## Questions for the owner

| # | Recommendation | Cost | Alternative |
|---|---|---|---|
| 1 | **The server's grant lets it write nothing:** only `UNDO_OWN`, for an actor that no other grant names, so it has nothing to undo (read in the code, not tried) | To write itself, it needs another grant | A device's grant. Whoever breaks into the server can then write, without a bound in v1 (D31) |
| 2 | **Without a proxy, hosts encrypt by themselves,** with TLS and a throwaway certificate. The proof says who is there | A TLS server in our program, beside the client that HTTPS needs anyway | HTTPS only. Two devices at home then need a certificate or a tunnel |
| 3 | **A revoked device delivers its earlier edits only after a new grant** | Until then they are missing elsewhere | It delivers without reading, like ADR 0024's outbox. So can a thief, for ever, and §7 needs one-way sessions |
| 4 | **A revocation signed by the root counts even while its dependencies are missing,** for sessions and signing, since a revoked device gets it alone | Changes S2 §2.6, which left this open. A faulty one blocks a device until it is judged | Only admitted ones count. A revoked device then goes on signing |
