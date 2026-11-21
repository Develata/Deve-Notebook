# 0024. Remote client mode for native apps

- Status: Proposed
- Date: 2026-11-20; revised 2026-11-21 after a GPT-6.2 adversarial review, with owner decisions on read trust and the outbox (D26)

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
- **Read trust.** Text ops are interpreted against their `text_parents` (§4). A full peer checks what it sees by replaying signed history; a client without a ledger sees whatever the server materializes.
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
   - Local IPC (Unix socket or named pipe) and remote WebSocket are two transports of the same protocol, with the same commands, events and error codes. This extends acceptance gate A4.
   - The client side lives in one crate shared by desktop and Android. A browser client reuses it only if O2 picks the self-drawn route.
   - Phase 2 designs the IPC protocol with this in mind, so remote mode needs no second command set.
   - **Versions and capabilities.** Phase 2 fixes an application protocol version and a capability list exchanged at connect. When no compatible version exists, the host refuses the session before accepting any write.
   - **Authorization per command.** The server authorizes every command for the session's device and account. Commands that only make sense on the local machine (host handover, local paths, the terminal) return a stable error code over WS. Greying out a button in the client is not the check.

3. **Reads, subscriptions and memory.**
   - Not run on the device: the redb ledger, the watcher, Markdown projection, peer sync, the archive, and a local CLI/MCP host.
   - Kept on the device: the editor model and rendering, the materialized state of open documents, and the outbox (decision 6).
   - A snapshot, a history page and a subscription are each bound to a repository, a branch and a Frontier. A subscription starts from the Frontier of the snapshot it follows, so no edit falls between the two.
   - History pages are anchored at a fixed Frontier, so paging neither skips nor repeats while others edit.
   - On reconnect the client resumes from its last cursor. If the cursor is no longer valid, for example after compaction, the client fetches a new snapshot and keeps its outbox.
   - History, anchors, playback and attribution come from the server on demand. They are cached in memory only.
   - Pages, messages, the receive queue and the cache have byte limits. A full receive queue applies backpressure instead of growing.

4. **Identity, enrolment and revocation.**
   - **Device key.** On first connect, the device generates its own Ed25519 device key and signs its own ops, as a full-mode device does.
     - On desktop the key is protected by the OS keychain.
     - On Android it uses the Keystore. The Keystore holds Ed25519 keys natively only from Android 13 (KeyMint 2), per AOSP; this is not yet verified on a device. Older versions would need a seed encrypted by a Keystore-held key. The fallback and the minimum version are left to the Android device spike.【开】
   - **Enrolment request.** The account and password authenticate the session and let the device submit an enrolment request. They never authorize an op or an enrolment by themselves. The request binds the server, the account, the `RepoId`, the new public key and the requested capability scope, and the new key signs it to prove possession.
   - **Approval.** The owner approves with the owner root key (§7). The approval screen shows the new key's fingerprint for comparison. The enrolment is a root-signed ledger op. Until it exists, the client is read-only.
   - **No device holds the owner key.** If none of the owner's devices holds the owner root key, approval needs the recovery bundle. Where the owner key may live in that case is open.【开】
   - **Membership.** A remote device that may write is a write member with a lease, like any device (ADR 0019).
     - It signs a compaction barrier only when its outbox is empty.
     - While it is disconnected, reclamation waits until its lease expires and it leaves the membership.
     - Its ops that arrive after that take the offline-rejoin path of §6: exact rejoin from the archive when reachable, otherwise a review proposal. The device shows that proposal to the user; it does not drop the edits silently.
   - **Revocation.** Revocation is a ledger op. The server ends the revoked device's sessions and subscriptions. Its ops are then judged by §4: rejected when the revocation is in their causal past, and accepted when it is concurrent with them.

5. **What remote mode trusts the server for.**
   - **Never signed by the server.** The device builds each op from the user's edit against its own copy of the document, and never signs op bytes supplied by the server.
   - **Checked before signing.** Repository, target, branch, author, capability, `text_parents` and `auth_deps` are checked against the device's own enrolment and capability.
   - **What the server cannot do.** It cannot forge, alter or re-parent this device's signed ops without the signature failing.
   - **What the server decides.** It decides what the device sees: the document text attached to a Frontier, history and attribution. It can also withhold or delay ops.
   - **Consequence, accepted for v1.** Ops are interpreted against `text_parents`, so a server that misreports the text of a Frontier can make the device sign an edit the user did not intend. v1 accepts this: remote mode trusts the server for reads, as a browser does, and the connect form says so. Owner decision, D26. Full mode keeps the stronger guarantee.
   - **Later hardening.** Owner-signed epoch manifests commit to per-document snapshot hashes. The client then fetches a snapshot plus the signed ops after it, replays them in memory, and checks the Frontier before signing.

6. **Disconnection and the outbox.**
   - **Three write states.** A write is composing (IME preedit, not yet an op), pending (signed, not acknowledged) or saved (acknowledged).
   - **When the connection drops.** Documents become read-only and a banner says so. A composition in progress may still commit; its op is signed and queued like any other pending op. After that no new edit, undo, adoption or anchor starts until the connection returns.
   - **The outbox.** Before an op is sent, its exact signed bytes and the request ID are written to a small outbox in the app's private storage. The entry is deleted when the host acknowledges it. The outbox holds only this device's pending writes for this repository: no history, no other actors' ops, and no ledger. Owner decision, D26.
   - **Limits.** The outbox has a byte limit. When it is full, editing pauses until acknowledgements arrive. It does not make remote mode offline-editable, and it does not hold unsigned preedit.
   - **Resend.** On reconnect, the client resends outbox entries in order, with the original signed bytes and request IDs. Lost acknowledgements are safe to retry any number of times.
     - The host records the request, the result and the deduplication key in the same transaction as the op (architecture §6), and acknowledges only after the commit.
     - A repeated request returns the original acknowledgement and is committed once (A1). This covers compound commands such as partial adoption, which produce one adoption receipt.
   - **Restart.** Closing the app or losing the process (Android process death included) loses nothing that reached the outbox. The next launch resends it. Closing the window therefore does not ask.
   - **Removing or revoking.** Removing the repository from the device, signing out, or revoking the device with a non-empty outbox discards writes that never reached the server. Removing and signing out ask first, and name the count. Revocation discards the outbox, since those ops would be rejected.

7. **Parity.** The app behaves like full mode wherever the host can do the work over the client protocol. Features fall into three groups.
   - **On the server's host, same as full mode:**
     - editing and live rendering;
     - review with partial adoption, external-change candidate review, per-actor undo;
     - history, anchors, playback and attribution;
     - repository settings;
     - search and plugins (Phase 9). Plugins run as their own actors on the server's host, with keys from the server's configuration.
   - **On the device:** the editor model and rendering, device settings (language, theme, keymap), the device key and the outbox.
   - **Unavailable, greyed out with the reason shown:**
     - Markdown files for external editors (there is no local projection) and "reveal in file manager";
     - local agents over stdio MCP (they use the server's HTTP MCP instead);
     - host handover and peer management, which are the server's concern;
     - offline editing.
     - The terminal panel's behaviour in remote mode is open.【开】
   - **While disconnected:** only what is cached in memory is readable. Uncached history pages, anchors and search wait for the connection.

8. **Switching.**
   - **Remote → full.** Creates a local replica of the same `RepoId` and syncs it fully. The switch waits until the outbox is empty.
   - **Full → remote.** First syncs local commits to the server. Then the window detaches from the local host. The host keeps running while other clients (CLI, MCP, other windows) use it, and follows the existing occupancy and handover rules (§5). Local data stays until the user removes it with the existing remove-repository flow.

9. **Transport security.**
   - The server URL must be HTTPS, and the WebSocket then uses WSS. The exception is loopback addresses only.
   - Remembered credentials go to the OS keychain.
   - Session tokens are short-lived and bound to the device's enrolment. The device key is what makes writes attributable.

## Consequences

- The Phase 5 client API must serve snapshots, history pages, review data and subscriptions to clients, all bound to Frontiers, not only sync.
- Proposed acceptance gates for remote mode, landing with the desktop shell (Phase 6) and with Android (Phase 8):
  - **Signing.** A remote client edits through WS. Its ops carry its own device signature and the right author.
  - **No local backend.** Run from a cold start through edit, disconnect, reconnect and quit. The app starts no host for the repository, whether separate or embedded. It opens or creates no ledger and runs no watcher, projection or peer sync. After switching from full mode with an old ledger still on disk, that ledger is not opened or modified. The outbox file is the only repository file written.
  - **Resend (A1 over WS).** Drop the connection before the commit, after the commit but before the acknowledgement, and across a host restart. Each resent request returns the original acknowledgement and is committed once. The ledger, adoption receipts and projection tasks each show one effect, across repeated reconnects.
  - **Process death.** Kill the app with pending writes; on Android this is process death in the background. On the next launch the outbox is resent and committed once. A composition that commits as the connection drops is kept.
  - **Protocol.**
    - The same command returns the same error code over IPC and WS (A4).
    - Local-only commands are refused over WS with a stable code.
    - A client with an incompatible protocol version is refused before any write.
    - An unauthorized session is refused.
  - **Subscriptions.**
    - An edit made between a snapshot and its subscription is not missed.
    - A slow consumer meets backpressure instead of unbounded memory.
    - A cursor invalidated by compaction leads to a fresh snapshot, with the outbox kept.
  - **Compaction.** Run the spike 3 scenario with a remote device holding outbox ops across sealing: it disconnects before the seal and reconnects after. Text, attribution and undo results match between the full and the compacted ledger.
  - **Enrolment.** These cases behave as decision 4 states:
    - a session with no enrolment;
    - an enrolled device;
    - a revoked device;
    - an expired subscription.
    The approval screen shows the key fingerprint.
  - **Android key.** On the owner's device and on the minimum supported configuration, generate the key, restart, retrieve the same public key, and sign a canonical op that the host verifies.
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
  - Until verifiable snapshots exist, a compromised server can mislead what a remote device signs (decision 5).

## References

- docs/architecture.md §4 (two dependency sets, signer and author, deterministic validity), §5 (process model), §6 (write path, compaction and rejoin), §7 (identity), §9 (platforms), O2, O8
- docs/roadmap.md Phases 1b (spike 3), 2 (A1, A4), 5, 5b, 6, 7, 8
- docs/adr/0019-peer-symmetric-sync-and-sealed-compaction.md
- docs/adr/0020-self-drawn-native-clients.md
- docs/adr/0023-localization-and-platform-conventions.md (stable codes over CLI, MCP and WS)
- docs/research/2026-11-18-decision-log.md (D25, D26, O8)
- docs/research/2026-11-21-adr0024-codex-review.md (review of the first draft)
- docs/research/2026-11-ui-reference/inventory.md (D8, D11, D12, D16)
- AOSP Keystore release notes for Android 13: https://source.android.com/docs/security/features/keystore
