# 0024. Remote client mode for native apps

- Status: Proposed
- Date: 2026-11-20. r2 (2026-11-21): first GPT-6.2 review, owner decisions on read trust and the outbox (D26). r3 (2026-11-21): second review.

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
- **Not every full-mode capability survives without local state.** These need it: offline editing, Markdown files on disk for external editors, and local stdio MCP.

Alternatives considered:

- **A native shell around a WebView** that loads the browser client. Rejected by ADR 0020: native clients are self-drawn.
- **Full mode with a read-only on-disk ledger cache.** It exceeds the "no local ledger" request, and still needs somewhere to keep input that has not reached the server.
- **Server co-signing for native clients** (signer ≠ author). It would trust the server with authorship. It stays an O8 option for browsers only.
- **Verifying every read on the device** by replaying signed history in memory. This is the strongest option. It is deferred (decision 5) because it needs verifiable snapshots that do not exist yet.

## Decision

1. **Two modes for native apps.**
   - **Full mode** is the current design: a local host, a local ledger, and the device as a peer.
   - **Remote mode** runs no local host for that repository. The app is a client of the host inside `deve serve`.
   - The mode is chosen per repository when connecting. The welcome screen offers both and states the trade-offs.

2. **One client protocol, two transports.**
   - The UI reaches a host only through the client protocol: commands, events and error codes.
   - Local IPC (Unix socket or named pipe) and remote WebSocket are two transports of the same protocol, with the same commands, events and error codes. A4 compares a command under the same permissions and failure conditions on both.
   - The client side lives in one crate shared by desktop and Android. A browser client reuses it only if O2 picks the self-drawn route.
   - Phase 2 designs the IPC protocol with this in mind, so remote mode needs no second command set.
   - **Versions and capabilities.** Phase 2 fixes an application protocol version and a capability list exchanged at connect. When no compatible version exists, the host refuses the session before accepting any write.
   - **Authorization per command.** The server authorizes every command for the session. Commands that only make sense on the local machine, such as host handover and local paths, return a stable error code over WS. Greying out a button in the client is not the check.

3. **Reads, subscriptions and memory.**
   - Not run on the device: the redb ledger, the watcher, Markdown projection, peer sync, the archive, and a local CLI/MCP host.
   - **Binding.** A snapshot, a history page and a subscription are each bound to a repository, a branch, a document or query, and a Frontier. A subscription starts from the Frontier of the snapshot it follows, so no edit falls between the two.
   - **Paging.** Within the fixed Frontier of a history listing, events follow one stable order: a topological order with `OpId` as the tie-break. Each page ends with its position in that order, so paging neither skips nor repeats while others edit.
   - **Resume.** On reconnect the client resumes from the last event it has applied, not the last it received. It fetches a new snapshot when it has no matching state in memory, or when the cursor is no longer valid, for example after compaction or expiry. A subscription cursor never holds back reclamation.
   - **Reconciliation.** After a new snapshot or a resume, the client checks each outbox entry against the snapshot's Frontier and the request receipts. A write that already landed is then not shown twice.
   - **Memory.** History, anchors, playback and attribution come from the server on demand, and are cached in memory only. Pages, messages, the receive queue and the cache have byte limits. A snapshot larger than one message is sent in chunks. A full receive queue applies backpressure instead of growing.

4. **Identity, enrolment and revocation.**
   - **Device key.** On first connect, the device generates its own Ed25519 device key and signs its own ops, as a full-mode device does.
     - On desktop the key is protected by the OS keychain.
     - On Android it uses the Keystore. The Keystore holds Ed25519 keys natively only from Android 13 (KeyMint 2), per AOSP; this is not yet verified on a device. Older versions would need a seed encrypted by a Keystore-held key. The fallback and the minimum version are left to the Android device spike.【开】
   - **Two kinds of session.**
     - An **enrolment session** is authenticated by the account and password. It can read what the account may read on the server, and submit an enrolment request. It cannot write.
     - A **device session** exists after enrolment, is bound to it, and carries writes.
     - When a session expires, the server stops its pushes, and the client signs in again.
   - **Enrolment request.** The request binds the server, the account, the `RepoId`, the new public key and the requested capability scope. The new key signs it together with a one-time challenge from the server, which proves possession and prevents replay.
   - **Approval.** The owner approves with the owner root key (§7), and the root signature covers the same fields. The owner compares the fingerprint on the approving screen with the one the new device shows. The enrolment is a root-signed ledger op; until it exists, the client is read-only.
   - **No device holds the owner key.** If none of the owner's devices holds the owner root key, the recovery bundle must first restore the ability to sign with it. Without root key material the device stays unenrolled. Where the owner key may live in that case is open.【开】
   - **Membership.** A remote device that may write is a write member with a lease, like any device (ADR 0019).
     - **Barrier.** It signs a compaction barrier at a Frontier `F` only when no write is in flight: its outbox is empty and no composition is open. After that, every write it makes is based on `F` or later, also after a restart.
     - **Disconnected.** If it signed the barrier before disconnecting, reclamation does not wait for it. If not, reclamation waits until its lease expires and it leaves the membership.
     - **Rejoin.** Its ops that arrive after it left the membership take exact rejoin from the archive (§6), with their original signatures and IDs.
     - **No local baseline.** A remote device has no local baseline, so it never builds a snapshot-rebuild proposal. While the archive is unreachable, its outbox entries stay pending and show as waiting.
     - **Forgotten history.** If an authorized `forget` removed the history they depend on, they cannot rejoin. The device shows the text they would insert, so the user can apply it again, and discards them only when the user confirms.
   - **Revocation.** Revocation is a ledger op.
     - The server ends the revoked device's sessions and subscriptions, and the device starts no new write.
     - The outbox is kept. The device delivers its already-signed ops through a delivery-only call that reads nothing; the call is authenticated by the device key.
     - The server judges each op by §4: rejected when the revocation is in its causal past, accepted when it is concurrent. Each entry is deleted once its verdict arrives, and a rejected entry's text is shown to the user first.

5. **What remote mode trusts the server for.**
   - **Never signed by the server.** The device builds each op from the user's edit against its own copy of the document, and never signs op bytes supplied by the server.
   - **Checked before signing.** Repository, target, branch, author, capability, `text_parents` and `auth_deps` are checked against the device's own enrolment and capability.
   - **What the server cannot do.** While the device key is not leaked, the server cannot forge, alter or re-parent this device's signed ops without the signature failing. The canonical bytes cover both dependency sets (§4).
   - **What the server can do.**
     - Decide what the device sees: the document text attached to a Frontier, history and attribution.
     - Serve an older but valid Frontier.
     - Withhold, delay, reorder or replay genuine ops. Honest peers still apply causal order, park ops with missing parents, and deduplicate.
     - Acknowledge a write and then drop it.
   - **Reads, accepted for v1.** Ops are interpreted against `text_parents`, so a server that misreports the text of a Frontier can make the device sign an edit the user did not intend. Remote mode trusts the server for reads, as a browser does, and the connect form says so. Owner decision, D26. Full mode keeps the stronger guarantee.
   - **Acknowledgements.** After an acknowledgement the device deletes its copy. The durability of a remote device's writes therefore rests on the host committing before it acknowledges (A1). A full-mode device keeps its own ops in its own ledger. This follows from having no local ledger (D25) and is recorded with D26.
   - **Later hardening.** Owner-signed epoch manifests commit to per-document snapshot hashes. The client then fetches a snapshot plus the signed ops after it, replays them in memory, and checks the Frontier before signing. This verifies the history it was given. It does not prove that the server gave the newest complete view.

6. **Disconnection and the outbox.**
   - **Three write states.** A write is composing (IME preedit, not yet an op), pending (signed, persisted, not acknowledged) or saved (acknowledged).
   - **Sign and persist as one step.**
     - The device signs the op and durably writes the signed bytes and request ID to the outbox. Only then does it mark the write pending and send it.
     - A process death before that write completes loses only that last edit, which was never sent or shown as pending. A death after it loses nothing.
   - **One entry per command.** An entry holds every op a command produces, such as both the reused and the new ops of a partial adoption, with the command's request ID, ops that others depend on first. Entries keep a durable order. An entry is deleted when the receipt for the whole command arrives.
   - **Deduplication.**
     - The host deduplicates by repository, signer and request ID, and compares the whole request. The same ID with different content returns a stable error.
     - The host records the request, the result and the deduplication key in the same transaction as the ops (architecture §6), and acknowledges only after the commit.
     - A repeated request returns the original acknowledgement and is committed once (A1). The original result stays retrievable across compaction and after a restore from backup, as the Phase 5 A1 gate requires.
   - **Limits.**
     - The outbox has a byte limit with a reserve for one composition commit. Editing pauses when only the reserve is left, until acknowledgements arrive.
     - The outbox does not make remote mode offline-editable, and it does not hold unsigned preedit.
   - **When the connection drops.** Documents become read-only and a banner says so.
     - Only the composition already open at that moment, bound to its document and baseline, may still commit or be cancelled. Its op uses the reserve.
     - A commit that does not fit is not signed. Its text stays on screen marked unsent, so the user can copy it.
     - No other new write starts: no edit, undo, adoption or anchor. Late or repeated IME callbacks after the drop are ignored.
   - **Resend.** On reconnect, the client resends outbox entries in order, with the original signed bytes and request IDs. Lost acknowledgements are safe to retry any number of times.
   - **Restart.** Closing the app or losing the process (Android process death included) loses nothing that reached the outbox. The next launch resends it. Closing the window therefore does not ask.
   - **Storage.** The outbox lives in the app's private storage, excluded from OS backup; on Android this is the no-backup directory. Each entry carries the device key ID, and entries under another key are ignored.
   - **Removing or signing out.** Removing the repository from the device or signing out with a non-empty outbox asks first. The dialog names the number of unconfirmed writes and says that these local copies will be abandoned. Revocation keeps the outbox (decision 4).

7. **Parity.** The app behaves like full mode wherever the host can do the work over the client protocol.
   - **On the device:** input, IME composition, layout and rendering, the editor model, device settings (language, theme, keymap), the device key and the outbox.
   - **On the server's host, through the client protocol as in full mode:**
     - authorization, materialization, queries and commits behind editing;
     - review with partial adoption, external-change candidate review, per-actor undo;
     - history, anchors, playback and attribution;
     - repository settings;
     - search and plugins (Phase 9). Plugins run as their own actors on the server's host, with keys from the server's configuration.
   - **Unavailable, greyed out with the reason shown:**
     - Markdown files for external editors (there is no local projection) and "reveal in file manager";
     - local agents over stdio MCP (they use the server's HTTP MCP instead);
     - host handover and peer management, which are the server's concern;
     - offline editing.
   - **Open:** whether the terminal panel exists in remote mode.【开】
   - **While disconnected:** only what is cached in memory is readable. Uncached history pages, anchors and search wait for the connection.

8. **Switching.**
   - A switch can be cancelled at any point. Cancelling keeps the outbox.
   - **Remote → full.**
     - Reuses the existing local replica of the same `RepoId`, after checking its unsynced commits; otherwise it creates one. Then it syncs fully.
     - Outbox entries are delivered first. While they cannot be, for example offline or waiting for the archive, the switch waits. The user can cancel, or abandon the entries explicitly with their count shown.
   - **Full → remote.**
     - Fixes the local Frontier at the moment of the switch and syncs local commits up to it to the server. Later writes by other local clients sync through the host as usual.
     - Then the window detaches from the local host. The host keeps running while other clients (CLI, MCP, other windows) use it, and follows the existing occupancy and handover rules (§5).
     - Local data stays until the user removes it with the existing remove-repository flow.

9. **Transport security.**
   - The server URL must be HTTPS, and the WebSocket then uses WSS. The exception is loopback addresses only.
   - Remembered credentials go to the OS keychain.
   - Session tokens are short-lived. A device session is bound to the device's enrolment (decision 4). The device key is what makes writes attributable.

## Consequences

- The Phase 5 client API must serve snapshots, history pages, review data and subscriptions to clients, all bound to Frontiers, not only sync. It also needs the delivery-only call for revoked devices.
- Proposed acceptance gates for remote mode, landing with the desktop shell (Phase 6) and with Android (Phase 8):
  - **Signing.** A remote client edits through WS. Its ops carry its own device signature and the right author.
  - **No local backend.**
    - The scope is the remote window and the processes it starts: no host for the repository (separate or embedded), no ledger opened or created, no watcher, projection or peer sync.
    - From a cold start through edit, disconnect, reconnect and quit, the outbox is the only repository data written.
    - After a switch from full mode with a CLI still connected to the local host, the remote window does not open the old ledger, and the CLI can still commit.
  - **Resend (A1 over WS).**
    - Drop the connection before the commit, after the commit but before the acknowledgement, and across a host restart.
    - Each resent request returns the original acknowledgement and is committed once. The ledger, adoption receipts and projection tasks each show one effect, across repeated reconnects and for a compound command.
    - The same request ID with different content returns the stable error.
  - **Process death.**
    - Kill the app right after signing returns, halfway through the outbox write, and after the entry is written but before it is sent. On Android this is process death in the background.
    - In the first two cases the edit is never sent and nothing is half-committed. In the third it is resent and committed once.
  - **Composition at disconnect.**
    - The open composition commits within the reserve.
    - A commit that does not fit stays on screen as unsent text.
    - Late and repeated IME callbacks are ignored.
  - **Protocol.**
    - The same command returns the same error code over IPC and WS under the same permissions (A4).
    - Local-only commands are refused over WS with a stable code.
    - A client with an incompatible protocol version is refused before any write.
    - An unauthorized session is refused.
  - **Subscriptions.**
    - An edit made between a snapshot and its subscription is not missed.
    - Paging under concurrent edits neither skips nor repeats.
    - Resuming after a received but unapplied event does not lose it.
    - A write whose acknowledgement was lost is not shown twice after a new snapshot.
    - A slow consumer meets backpressure instead of unbounded memory.
    - A cursor invalidated by compaction leads to a fresh snapshot, with the outbox kept.
  - **Compaction (spike 3 with a remote device).**
    - The device signs the barrier, then disconnects: reclamation does not wait for it.
    - The device disconnects holding outbox ops and no barrier: reclamation waits for its lease to expire. On reconnect the ops rejoin exactly from the archive with their original signatures and IDs, and text, attribution and undo results match between the full and the compacted ledger.
    - With the archive unreachable, the entries stay waiting and no proposal is generated.
  - **Revocation.**
    - The device signs `x` and disconnects, and the owner revokes it concurrently. `x` arrives through the delivery-only call and is accepted.
    - An op with the revocation in its causal past is rejected, and its text was shown first.
    - The revoked device's sessions and subscriptions end.
  - **Enrolment.**
    - An enrolment session can read and submit a request but cannot write.
    - A replayed challenge is refused.
    - The approval covers the request's fields and shows the fingerprint.
    - An expired session stops receiving pushes.
  - **Android key.** On the owner's device and on the minimum supported configuration, generate the key, restart, retrieve the same public key, and sign a canonical op that the host verifies.
  - **Android backup.** Restoring an older backup brings back no outbox entries.
  - **Footprint.** Measure peak RSS and disk use of remote mode against full mode on the same document set, counting child processes.
- UI reference boards:
  - D11: connect form with the mode choice;
  - D12: remote chrome and the info popover;
  - D8 ⑤: disconnected state with pending writes;
  - D16 ⑥: removing a remote repository with unsent writes.
- Risks:
  - History and playback depend on server latency.
  - Server load grows with remote clients.
  - Users may expect offline editing; the welcome screen states that remote mode needs a connection.
  - Until verifiable snapshots exist, a compromised server can mislead what a remote device signs. A dishonest server can also lose acknowledged writes (decision 5).

## References

- docs/architecture.md §4 (two dependency sets, signer and author, deterministic validity), §5 (process model), §6 (write path, compaction and rejoin), §7 (identity), §9 (platforms), O2, O8
- docs/roadmap.md Phases 1b (spike 3), 2 (A1, A4), 5, 5b, 6, 7, 8
- docs/research/2026-11-crdt/report.md §4.4 step 6 (rejoin paths)
- docs/adr/0019-peer-symmetric-sync-and-sealed-compaction.md
- docs/adr/0020-self-drawn-native-clients.md
- docs/adr/0023-localization-and-platform-conventions.md (stable codes over CLI, MCP and WS)
- docs/research/2026-11-18-decision-log.md (D25, D26, O8)
- docs/research/2026-11-21-adr0024-codex-review.md (review of the first draft)
- docs/research/2026-11-21-adr0024-r2-codex-review.md (review of r2)
- docs/research/2026-11-ui-reference/inventory.md (D8, D11, D12, D16)
- AOSP Keystore release notes for Android 13: https://source.android.com/docs/security/features/keystore
- Android Auto Backup file scope: https://developer.android.com/identity/data/autobackup
