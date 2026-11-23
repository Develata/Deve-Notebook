# 0024. Remote client mode for native apps

- Status: Proposed
- Date: 2026-11-20. Revisions:
  - r2 (2026-11-21): after the first GPT-6.2 review; owner decisions on read trust and the outbox (D26).
  - r3 (2026-11-21): after the second review.
  - r4 (2026-11-22): after the third review, with D30 applied. "Changes in r4" is at the end.
  - D31 (2026-11-22) moved the epoch protocol to rules v2. Under rules v1:
    - The barrier, lower-bound, lease-expiry and rejoin parts of decision 4 apply from rules v2, as do the compaction gates.
    - There are no seals. A revoked device's ops concurrent with its revocation stay accepted, with no bound. This includes ops signed with a stolen key, and is a stated product limit of v1. Rules v2 removes it, and it is a gate before the first release.
    - The r4 review's blockers 1–3 therefore move to rules v2. Its other findings are fixed in r5.
  - D33 (2026-11-24) moved adoption receipts out of rules v1. The `AdoptionReceipt` of decision 6 and of the consequences applies from the rules version that introduces adoption (`docs/work/adoption.md`). The r4 review's blocker 7 moves there.

## Context

In the current design every native client (desktop, Android) is a full peer. It opens or connects to a local host process (architecture §5), and the host owns:

- the redb ledger and the cold-archive handling;
- the watcher and Markdown projection;
- peer sync.

The owner asked for a light mode (2026-11-19). For someone who only uses the remote server, the native app should load no heavy backend. It should connect to the server with a URL and account credentials, and otherwise behave exactly like the normal native app. The legacy product had a similar setting ("本地后端 / 远端后端", desktop `--remote-url`).

Forces:

- **Memory, disk and battery**, especially on Android. A full peer keeps the hot ledger, an index and a projection directory on the device.
- **Shared endpoints.** Phase 5 adds a client API (WS/HTTP) on `deve serve`, and Phase 7 browser editing uses it too. A native remote client can reuse those endpoints.
- **Signing and authorship.** The device's writes must carry the device's own signature; the server must never sign for it. Signer and author are separate fields (§4), and browser signing is still open (O8).
- **Trust without a ledger.** Text ops are interpreted against their `text_parents` (§4). A full peer checks what it sees by replaying signed history, and keeps its own ops in its own ledger. A client without a ledger sees whatever the server materializes, and keeps a write only until the server acknowledges it.
- **Not every full-mode capability survives without local state.** Offline editing, Markdown files on disk for external editors, and local stdio MCP all need it.

Alternatives considered:

- **A native shell around a WebView** that loads the browser client. Rejected by ADR 0020: native clients are self-drawn.
- **Full mode with a read-only on-disk ledger cache.** It exceeds the "no local ledger" request, and still needs somewhere to keep input that has not reached the server.
- **Server co-signing for native clients** (signer ≠ author). It would trust the server with authorship. It stays an O8 option for browsers only.
- **Verifying every read on the device** by replaying signed history in memory. This is the strongest option. It is deferred (decision 5) because it needs verifiable snapshots, which need a later rules version.

## Decision

1. **Two modes for native apps.**
   - **Full mode** is the current design: a local host, a local ledger, and the device as a peer.
   - **Remote mode** runs no local host for that repository. The app is a client of the host inside `deve serve`.
   - The mode is chosen per repository when connecting. The welcome screen offers both and states the trade-offs.

2. **One client protocol, two transports.**
   - **Same protocol.**
     - The UI reaches a host only through the client protocol: commands, events and error codes.
     - Local IPC and remote WebSocket are two transports of the same protocol. A4 compares a command under the same permissions on both.
   - **Shared client crate.**
     - The client side lives in one crate shared by desktop and Android.
     - A browser client reuses it only if O2 picks the self-drawn route.
   - **Versions and capabilities** are exchanged at connect. A host refuses an incompatible session before any write.
   - **Authorization per command.** The server authorizes every command. Local-only commands return a stable error code over WS.

3. **Reads, subscriptions and memory.**
   - **Not run on the device:** the redb ledger, the watcher, Markdown projection, peer sync, the archive, and a local CLI/MCP host.
   - **Binding.** A snapshot, a history page and a subscription are each bound to a repository, a branch, a document or query, and a Frontier. A subscription starts from its snapshot's Frontier.
   - **Paging.** Within a fixed Frontier, events follow one stable order. Pages neither skip nor repeat. The order and the cursor encoding belong to the protocol spec.
   - **Resume.** The client resumes from the last event it has applied. It fetches a new snapshot when its state does not match or the cursor is invalid. A cursor never holds back reclamation.
   - **Reconciliation.** A client without a ledger cannot walk a closure. For each outbox entry and a given snapshot and branch, the host therefore answers one of:
     - **included:** the snapshot already contains it;
     - **committed after:** it is committed, but after the snapshot;
     - **unknown.**

     The editor's overlay and the resend decision follow that answer. Deleting an entry still needs its terminal receipt (decision 6).
   - **Memory.**
     - Pages, messages, the receive queue and the cache have byte limits.
     - A snapshot has a limit on total decoded size. Only one is assembled at a time.
     - A complete snapshot and its Frontier become visible together. An interrupted one is discarded, and the previous complete state stays.
     - A full receive queue applies backpressure.

4. **Identity, enrolment, membership and revocation.**
   - **Device key.** The device generates its own Ed25519 key and signs its own ops, as a full-mode device does.
     - **Desktop:** the OS keychain.
     - **Android:** the Keystore. Native Ed25519 needs KeyMint 2 (Android 13), reported as hardware keystore feature version 200.
     - Older or incapable devices use a seed encrypted by a Keystore-held key, or stay read-only. The fallback and the minimum version are left to the Android device spike.【开】
   - **Two kinds of session.**
     - An **enrolment session**, authenticated by account and password, can read what the account may read and submit an enrolment request. It cannot write.
     - A **device session** carries writes. Issuing or renewing one requires a challenge signed by the device key.
     - When a session expires, the server stops its pushes. Session expiry is the server's serving decision, never an op-validity rule.
   - **Enrolment request** (outside the op DAG). This is the device-key-signed record that the owner approves.
     - It is signed by the new device key under its own signing domain.
     - It binds the server, the account, the `RepoId`, the new public key, the requested scope and a one-time challenge.
     - The server consumes the challenge once.
   - **Approval** is a root-signed capability grant (F12), whose payload names:
     - the authorized signer key;
     - the authors it may sign for (the account's actor);
     - the branch scope and op types;
     - its `lease_term`;
     - the digest of the enrolment request.

     Peers validate the grant from the root signature and ledger facts alone. They never ask the server whether a challenge was fresh. B5 publishes a pair of canonical signed examples, request and grant, before it encodes grants.

     The owner compares the fingerprint on the approving screen with the one the device shows. Until the grant exists, the client is read-only.
   - **No device holds the owner key.** The recovery bundle must first restore the ability to sign with it. Where the owner key lives in that case is open.【开】 Root-key rotation and loss recovery are not in rules v1 (D34; `docs/work/1b-b5.md` G6).
   - **Membership** (D30: membership and lease are fields of grants).
     - **Write member.** A remote device that may write is a write member while one of its write grants is active.
     - **Suspension.** On lease expiry the owner suspends a grant with a revocation that names that grant.
     - **Barrier** (`docs/work/1b-compaction.md`).
       - The device signs a barrier only after reconciliation shows an empty outbox, and with no composition open.
       - Before sending it, the device records `(k, F)` durably for `(RepoId, device key)` in the outbox's control metadata.
       - Barrier signing and the queueing of other signed ops are serialized across every window and process that uses the key.
       - If the device is shown a view below its recorded bound (the server may serve an older Frontier, decision 5), it stays read-only.
     - **Disconnected.** A device that signed the barrier does not hold back reclamation. One that did not holds it back until its grant is suspended.
     - **Rejoin.** Ops signed before suspension that arrive after the seal are late (`1b-compaction.md` §3). The server keeps them and turns them into rejoin work:
       - an exact rejoin on an isolated branch where their base is held;
       - otherwise a proposal that the server builds, because it holds or can fetch the base (ADR 0019, D15 6.2).

       The device's entry ends with the terminal receipt "held for rejoin". The device never needs a local baseline.
     - **Forgotten history.** If an authorized `forget` removed the base, the server shows the recoverable material of each op for review, and discards it only when the user confirms. The material is the inserted text, the target IDs, the base and the action.
   - **Revocation** is a ledger op that names a grant.
     - The server ends the revoked device's sessions and subscriptions. An honest client that learns of the revocation signs nothing further, and an open composition stays as unsent text.
     - **The outbox is kept.**
       - The device delivers already-signed ops through a delivery-only call. The call reads nothing, is authenticated by the device key, and reuses the original deduplication records.
       - Each op is judged by architecture §4. It is rejected when the revocation is in its causal past, and accepted when it is concurrent.
     - **Stolen keys.** No receiver can tell an op signed before the revocation from one that a holder of a stolen key signs later on old parents. Both are concurrent with the revocation, and both are accepted.
       - The exposure ends at the first seal that includes the revocation and the grant's suspension. After it, every such op is late (`1b-compaction.md` §3.4).
       - Sealing can be delayed by partitions, so this is a bound on progress, not on time.
       - This is an accepted product limit, stated on the device-management screen.
     - **Account and device are separate.** Revoking a device does not revoke the account's password. Disabling account read access is a separate owner action.

5. **What remote mode trusts the server for.**
   - **Never signed by the server.** The device builds each op from the user's edit against its own copy of the document, and never signs op bytes supplied by the server.
   - **Checked before signing:**
     - repository, target, branch, author and capability;
     - `text_parents` and `auth_deps`;
     - the device's own barrier bound.
   - **What the server cannot do.** While the device key is not leaked, the server cannot forge, alter or re-parent the device's ops.
   - **What the server can do:**
     - decide what the device sees;
     - serve an older Frontier;
     - withhold, delay, reorder or replay genuine ops;
     - acknowledge a write and then drop it.
   - **Reads, accepted for v1** (owner decision, D26). A server that misreports the text of a Frontier can make the device sign an edit the user did not intend. Remote mode trusts the server for reads, as a browser does, and the connect form says so. Full mode keeps the stronger guarantee.
   - **Acknowledgements.** After a terminal receipt, the device deletes its copy. Durability therefore rests on the host committing before it answers (A1). This follows from having no local ledger (D25), and is recorded with D26.
   - **Later hardening.** A later rules version adds a versioned state commitment to epoch manifests, bound to the `RepoId`, document, branch and Frontier. It commits to character IDs, attribution and undo state, not just text bytes. A client can then replay a verified snapshot and its signed tail before signing. This verifies the history it was given, but not that it is the newest. Op v1 manifests carry no such commitment.

6. **Disconnection and the outbox.**
   - **Write states:**
     - **composing:** IME preedit, not yet an op;
     - **pending:** signed, persisted, without a terminal receipt;
     - **saved:** terminal receipt received;
     - **unsent:** not signed or not persisted, still on screen.
   - **Sign and persist as one step.**
     - The device signs the op and durably writes the signed bytes and request ID to the outbox, and only then sends it.
     - A process death before that write completes loses only that last edit. This is D26 as narrowed by D30: nothing that reached the outbox is lost.
     - If quota, signing or persistence fails, the text stays on screen as unsent, with retry, copy and abandon.
   - **One entry per command.**
     - An entry holds every op a command produces, and its request ID.
     - For a partial adoption, that is the reused ops, any new ops, and the `AdoptionReceipt` the device signs as approver (F12, D30).
     - A command is atomic: the host commits all its ops or none.
     - Entries keep a durable order.
   - **Receipts.** Only a terminal receipt deletes an entry. It must match the request's subject, ID and content. The host's answers are:
     - **terminal:** `committed`, `rejected` (with the stable error), and `held for rejoin`;
     - **non-terminal:** `waiting`, for a missing parent or a pending verification.

     A rejected entry shows its recoverable material until the user disposes of it.
   - **Deduplication.**
     - The host deduplicates by repository, signer and request ID, and compares the whole request.
     - It records the request digest, the result and the deduplication key in the same transaction as the ops, and answers only after the commit.
     - A repeated request returns the original receipt.
     - The guarantee covers restores from a backup that includes the transaction. A request committed after the restore point is answered "unknown".
     - After a `forget`, the record keeps only the digest and a stable "forgotten" result.
   - **Limits.**
     - The outbox has a byte limit with a reserve for one composition commit.
     - It does not make remote mode offline-editable.
   - **When the connection drops.** Documents become read-only and a banner says so.
     - Only the composition open at that moment may still commit or be cancelled, within the reserve. A commit that does not fit is not signed and stays unsent.
     - No other new write starts. Late IME callbacks are ignored.
   - **Resend.** On reconnect, entries are resent in order with their original bytes and request IDs.
   - **Restart.** Nothing that reached the outbox is lost.
     - Closing the window does not ask, unless unsent text is on screen.
     - Commits from several windows are serialized through the one signing discipline of decision 4.
   - **Storage.** The outbox and its control metadata live in private storage, excluded from OS backup; on Android this is the no-backup directory.
     - Each entry carries its device key ID.
     - Entries under an old or invalid key are shown with their count. They can be forwarded through an authorized channel after their original signature is verified, and are never silently re-signed with a new key.
   - **Removing or signing out** with a non-empty outbox asks first, naming the number of entries.

7. **Parity.** The app behaves like full mode wherever the host can do the work over the client protocol.
   - **On the device:**
     - input, IME composition, layout and rendering, and the editor model;
     - device settings;
     - the device key and the outbox.
   - **On the server's host:**
     - authorization, materialization, queries and commits;
     - review with partial adoption, external-change review, and per-actor undo;
     - history, anchors, playback and attribution;
     - repository settings;
     - search and plugins (Phase 9).
   - **Unavailable, greyed out with the reason shown:**
     - Markdown files for external editors, and "reveal in file manager";
     - local stdio MCP;
     - host handover and peer management;
     - offline editing.
   - **Open:** whether the terminal panel exists in remote mode.【开】
   - **While disconnected:** only what is cached in memory is readable.

8. **Switching.**
   - **Handover point.** The window first finishes or cancels its own composition and in-flight commands. Other clients of the host keep running.
   - **Cancelling** a switch keeps the remaining entries. Saved and abandoned results stay as they are.
   - **Remote → full.**
     - Reuses the existing local replica of the same `RepoId`, after checking its unsynced commits, or creates one, then syncs fully.
     - Outbox entries are delivered first. The switch waits while they cannot be, and the user can cancel or abandon them explicitly.
   - **Full → remote.**
     - After the handover point, fixes the local Frontier and syncs local commits up to it.
     - The window then detaches from the local host, which keeps serving its other clients (§5).
     - Local data stays until the user removes it.

9. **Transport security.**
   - **Transport.** The server URL must be HTTPS, and the WebSocket uses WSS. The exception is loopback addresses only.
   - **Credentials.** Remembered credentials go to the OS keychain.
   - **Sessions.** Session tokens are short-lived. A device session is bound to the device's grant and renewed by a device-key challenge. The device key is what makes writes attributable.

## Consequences

- **Client API (Phase 5).** It must serve, all bound to Frontiers:
  - snapshots, history pages, review data and subscriptions;
  - the reconciliation answers of decision 3;
  - the terminal and non-terminal receipts of decision 6;
  - the delivery-only call.
- **Format inputs for Op v1** (`docs/work/1b.md`, B5 and B7):
  - the enrolment grant's contents, with a pair of canonical examples;
  - revocation naming a grant;
  - `AdoptionReceipt` (D30);
  - the barrier lower bound, which is local metadata, not an op.
- **Acceptance gates for remote mode** (Phase 6, and Phase 8 for Android). Step-by-step scripts are in `docs/work/remote-mode-gates.md`.
  - **Signing:** device signature, right author.
  - **No local backend:** the outbox is the only repository data written.
  - **Resend (A1):** one effect per request, including compound commands and partial responses; terminal receipts only; backup restore points.
  - **Process death and write failures:** D26 as narrowed by D30; unsent text stays visible.
  - **Composition at disconnect.**
  - **Protocol:** A4 parity; refusals.
  - **Subscriptions:** no gaps or repeats; reconciliation answers; snapshot size limit.
  - **Compaction:** barrier and lower bound; lease expiry; late ops held for rejoin by the server.
  - **Revocation:** concurrent accepted, causal-past rejected, the material shown.
  - **Enrolment:** read-only session; challenge replay refused; grant replayable from the ledger.
  - **Mode switch:** the handover point.
  - **Android:** key capability; backup exclusion.
  - **Footprint:** remote against full.
- **UI reference boards:** D11 (connect form), D12 (remote chrome), D8 ⑤ (disconnected with pending writes), D16 ⑥ (removing a remote repository with unsent writes).
- **Risks:**
  - History and playback depend on server latency.
  - Server load grows with remote clients.
  - Users may expect offline editing.
  - Until verifiable snapshots exist, a compromised server can mislead what a remote device signs, and can lose acknowledged writes.
  - A stolen device key can write until the next seal that includes its revocation (decision 4).

## Changes in r4 (from the r3 review, `docs/research/2026-11-22-adr0024-r3-codex-review.md`)

| r3 finding | Fix |
|---|---|
| B1 Delivery after revocation | The honest-client scope stated; the stolen-key limit, bounded by the next seal, accepted as a product limit (decision 4) |
| B2 Rejoin without archive | Late ops are held by the server, which builds the proposal; the device never needs a baseline (decision 4); no exception to ADR 0019 |
| B3 Barrier bound across restart | Durable bound in the outbox control metadata, serialized signing, read-only below the bound (decision 4) |
| B4 What the root signs | Enrolment request outside the DAG; grant payload contents and request digest; canonical examples in B5 (decision 4) |
| B5 Adoption approval facts | `AdoptionReceipt` signed by the device as approver, carried in the command's entry (decision 6; D30) |
| B6 Per-op verdicts versus whole commands | Atomic commands; terminal and non-terminal receipts (decision 6) |
| S1 Time bases | Session expiry is serving only; device-key challenge on session renewal; account and device separated (decisions 4, 9) |
| S2 Backup restore and acknowledgements | Guarantee scoped to backups that include the transaction; "forgotten" result (decision 6) |
| S3 Material for rejected and old-key entries | Recoverable material kept until disposal; old-key entries forwarded, never re-signed (decisions 4, 6) |
| S4 Write failures | The unsent state (decision 6) |
| S5 Included versus committed | Three reconciliation answers (decision 3) |
| S6 Snapshot reassembly | Size limit, one at a time, atomic visibility (decision 3) |
| S7 Switch cut-off | The handover point (decision 8) |
| S8 Snapshot commitment | Later rules version; not in Op v1 (decision 5) |
| V1 Android Ed25519 | Feature version 200 noted; verified by the device spike (decision 4; gates) |
| V2 Backup scope | Side files in the gate (`remote-mode-gates.md`) |
| V3 D26 narrowing | Confirmed by the owner (D30) |
| N1 Executable detail in the ADR | Moved to `docs/work/remote-mode-gates.md` |

## References

- docs/architecture.md §4 (two dependency sets, signer and author, deterministic validity), §5 (process model), §6 (write path, compaction and rejoin), §7 (identity), §9 (platforms), O2, O8
- docs/roadmap.md Phases 1b (spike 3), 2 (A1, A4), 5, 5b, 6, 7, 8
- docs/work/1b-compaction.md and docs/work/1b-compaction-tables.md (epochs, barriers, late ops)
- docs/work/remote-mode-gates.md (gate scripts)
- docs/research/2026-11-crdt/report.md §4.4 step 6 (rejoin paths)
- docs/adr/0019-peer-symmetric-sync-and-sealed-compaction.md
- docs/adr/0020-self-drawn-native-clients.md
- docs/adr/0023-localization-and-platform-conventions.md (stable codes over CLI, MCP and WS)
- docs/research/2026-11-18-decision-log.md (D25, D26, D30, O8)
- docs/research/2026-11-21-adr0024-codex-review.md, 2026-11-21-adr0024-r2-codex-review.md, 2026-11-22-adr0024-r3-codex-review.md
- docs/research/2026-11-ui-reference/inventory.md (D8, D11, D12, D16)
- AOSP Keystore release notes for Android 13: https://source.android.com/docs/security/features/keystore
- Android PackageManager `FEATURE_HARDWARE_KEYSTORE`: https://developer.android.com/reference/android/content/pm/PackageManager#FEATURE_HARDWARE_KEYSTORE
- Android Auto Backup file scope: https://developer.android.com/identity/data/autobackup
