# Remote mode acceptance gates (ADR 0024)

The executable detail behind the outcome gates in ADR 0024 "Consequences". It moved here from the ADR at r4, after review finding N1: an ADR keeps the decisions, a work item keeps the scripts.

- **Lands with:** the desktop shell (roadmap Phase 6), and Android and iOS/iPadOS (Phase 8; iOS added by D58).
- **Docs it updates:** this file, and the Phase 6 and Phase 8 gate lines in the roadmap.

## Signing

A remote client edits through WS. Its ops carry its own device signature and the right author.

## No local backend

- **Scope:** the remote window and the processes it starts. They run no host for the repository, separate or embedded. They open or create no ledger, and run no watcher, projection or peer sync.
- **Writes:** from a cold start through edit, disconnect, reconnect and quit, the outbox (entries and control metadata) is the only repository data written.
- **After a switch from full mode** (platforms with both modes): a CLI is still connected to the local host. The remote window does not open the old ledger, and the CLI can still commit.

## Resend (A1 over WS)

- **Drop points:** before the commit, after the commit but before the acknowledgement, and across a host restart.
- **Expected:**
  - Each resent request returns its current state: a recorded terminal receipt as it was, and a fresh evaluation for `waiting`. It is committed once.
  - The ledger, the request records and the projection tasks each show one effect, across repeated reconnects. Adoption receipts are not in rules v1 (D33).
  - The same request ID with different content returns the stable error.
- **Compound commands:**
  - A response arrives partially, then the connection drops.
  - One op lacks a parent, and the parent arrives later.
  - The command commits, the device is revoked, and the device retries.

  Expected: the entry is deleted only on the terminal receipt for the whole request.
- **Backup restore:**
  - A request committed after the restore point is answered "unknown".
  - One committed before it returns its original receipt.

## Process death

- **Kill points:** right after signing returns, halfway through the outbox write, and after the entry is written but before it is sent. On Android this is process death in the background.
- **Expected:** in the first two cases the edit is never sent and nothing is half-committed (D26 as narrowed by D30). In the third, it is resent and committed once.
- **Write failures:** quota, signing and persistence failures each leave visible unsent text that can be retried, copied or abandoned.

## Composition at disconnect

- The open composition commits within the reserve, to its original document and base, even if the window has since switched documents.
- A commit that does not fit stays on screen as unsent text.
- Late and repeated IME callbacks are ignored.

## Protocol

- The same command returns the same error code over IPC and WS under the same permissions (A4).
- Local-only commands are refused over WS with a stable code.
- A client with an incompatible protocol version is refused before any write.
- An unauthorized session is refused.

## Subscriptions

- An edit made between a snapshot and its subscription is not missed.
- Paging under concurrent edits neither skips nor repeats.
- Resuming after a received but unapplied event does not lose it.
- A write whose acknowledgement was lost is not shown twice after a new snapshot. The host's three answers are covered:
  - included in this snapshot;
  - committed, not in the snapshot's closure (D56's wording erratum: a set relation, not a time order);
  - unknown.
- With a reused Frontier, an op committed earlier but outside that Frontier's closure is answered as committed, not included (S2's `view.inclusion` erratum).
- A slow consumer meets backpressure instead of unbounded memory.
- A snapshot larger than the reassembly limit is refused with a stable error, and the previous complete state stays visible.
- A cursor invalidated by compaction leads to a fresh snapshot, with the outbox kept.

## Compaction

Rules v2 (D31). Barriers, the lower bound, lease expiry under seals, late ops and rejoin are gates of [epochs-v2.md](epochs-v2.md). Under rules v1 nothing is reclaimed.

## Receipts (ADR 0024 r5, decision 6)

One case per row of decision 6's table:

| Entry | Expected receipt |
|---|---|
| An op that fails a stage 2–11 check, and a copy with a bad signature | `rejected`, with the op and its code |
| An op that depends on an op seen only in an earlier rejected entry from the same device | `rejected` (not `waiting`) |
| An op that depends on an op of an earlier rejected entry that was admitted by another path | not rejected for that dependency |
| An op in document Y that depends on a held op in document X (`DependsOnHeld`) | `rejected` with `DependsOnHeld` |
| An op beyond a lowered test limit | `rejected` with `CapacityExceeded` |
| An op whose dependency is missing, then arrives | `waiting`, then `committed` on resend |
| Every op admitted, and later resent | `committed`, then the same `committed` |

- **No partial commit.** No case commits part of an entry.
- **The rejected record:** kill the app after the rejected record is written but before the entry is deleted. On restart, the resend returns the same `rejected`, and the record shows the material once.
- **Receipt matching:** two entries with request ID 7, one under an old key and one under a new key; the old one's `committed` arrives late. Only the matching entry is deleted.
- **One settler per key:** the same key enrols through origin A, then tries through origin B: the second approval is refused. A request whose proof names A, delivered to B, is forwarded, never settled by B.
- **A proof that names the wrong settler:** a validly signed request from the key, whose proof names B, while the key is bound to A. B writes no op, no settlement record and no projection task, even though the key holds a valid ordinary grant. The same holds for a key granted only in full mode, which has no remote binding.
- **Settling across hosts:** host A commits a request and the acknowledgement is lost; the device resends through host B, which serves the same repository. B forwards to A, and the device gets A's original receipt. When A is unreachable, the entry stays. The same request key with different content sent through A and through B meets the one record and gets the stable conflict.
- **Delivery after a revocation (D163):** the device writes `x`, disconnects before the first send, then learns of its revocation on reconnect. `x` is refused without a receipt and stays in the outbox. After a new grant for the key `x` is delivered with the proof stored at write time, and nothing is signed again.

## Revocation

- The device signs `x` and disconnects, and the owner revokes it concurrently. `x` is not taken, from the device or from anybody who passes its request on, until the key has a new grant. Then it is accepted (D163).
- A key holding two grants is revoked as a device: both grants are revoked, and an op under either one with the revocations in its past is rejected.
- An op with the revocation in its causal past is rejected, and its recoverable material is shown first.
- The revoked device's sessions and subscriptions end.
- A device that learns of its revocation while composing does not sign the composition, and the text stays as unsent.

## Enrolment

- An enrolment session can read and submit a request, but cannot write.
- A replayed challenge is refused, and so is a challenge presented by a session other than the one it was issued to.
- **Approval negative cases (decision 4's table):**
  - a request for another account than the session's;
  - a grant whose `grantee`, `enrolment` or `authors` differs from the request;
  - a widened scope without the owner's explicit choice;
  - a fingerprint mismatch;
  - re-approval of a digest whose grant was revoked, which requires a new request.
- **Issuance:**
  - two approvers that can use the root key both try to approve one digest: one grant results;
  - a crash after the decision is recorded but before the grant is sent, then a retry: the recorded grant is re-sent;
  - a crash after signing but before the decision is recorded: that grant is never released;
  - the issuance record restored from a backup older than a released grant: approval pauses;
  - an uncertain issuance record: approval pauses.
- The root-signed grant commits to the request's digest. Replicas replay it from ledger facts alone.
- The approval screen shows the fingerprint.
- An expired session stops receiving pushes.

## Mode switch

Platforms with both modes only.

- The window's handover point is observed: from the start of the switch no new input is accepted, and its composition and in-flight commands finish or are cancelled before the outbox drains or the Frontier is fixed.
- Cancelling keeps the remaining entries.

## Android

- **Key.** On the owner's device and on the minimum supported configuration: record the system version, the keystore feature version, the provider and the security level. Generate the key, restart, retrieve the same public key, and sign a canonical op that the host verifies. A device without the capability falls back read-only, or to the verified seed path.
- **Backup.** Before the backup, create an identifiable pending entry and a durable rejected record, and confirm that both and their control metadata exist (owner, 2026-12-17: otherwise the check passes with nothing to exclude). Back up, confirm or abandon the entry, restore cleanly, and check by their identifiers that no old queue entry, rejected record, control metadata, temporary file or database side file comes back. Desktop backup exclusion is verified per platform.

## iOS/iPadOS (D58, D111)

iOS/iPadOS has both modes from its first version (ADR 0024 decision 1, D111). It runs the shared remote-mode gates, those for platforms with both modes included, and the iOS/iPadOS gates below; the Android section is Android's. The gates of full mode on iOS are in the roadmap, Phase 8.

- **Key.** On a real device and on the minimum supported configuration: record the system version, the device model and where the key is kept (ADR 0024 decision 4 leaves this to the spike). Generate the key, restart, retrieve the same public key, and sign a canonical op that the host verifies.
- **Backup.** Before the backup, create an identifiable pending entry and a durable rejected record, and confirm that both and their control metadata exist. Back up, confirm or abandon the entry, restore, and check by their identifiers that no old queue entry, rejected record, control metadata, temporary file or database side file comes back. What a restore does to the device key is recorded and decided by the spike, not assumed here.
- **Termination.** The system terminates the app in the background with entries pending. On the next launch the entries are resent, and each request settles once.

## Footprint

Platforms with both modes. Measure peak RSS and disk use of remote mode against full mode on the same document set, counting child processes.
