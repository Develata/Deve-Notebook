# 0024. Remote client mode for native apps

- Status: Proposed
- Date: 2026-11-20

## Context

Today every native client (desktop, Android) is a full peer. It opens or connects to a local host process (architecture §5), and the host owns:

- the redb ledger and the cold-archive handling;
- the watcher and Markdown projection;
- peer sync.

The owner asked for a light mode (2026-11-19). For someone who only uses the remote server, the native app should load no heavy backend. It should connect to the server with a URL and account credentials, and otherwise behave exactly like the normal native app. The legacy product had a similar setting ("本地后端 / 远端后端", desktop `--remote-url`).

Forces:

- **Memory, disk and battery**, especially on Android. A full peer keeps the hot ledger, an index and a projection directory on the device.
- **Shared endpoints.** Phase 5 adds a client API (WS/HTTP) on `deve serve`, and Phase 7 browser editing uses it too. A native remote client can reuse those endpoints.
- **Signing and authorship.** These must stay trustworthy without trusting the server more than in full mode. Signer and author are separate fields (§4), and browser signing is still open (O8).
- **Not every full-mode capability survives without local state.** These need it: offline editing, Markdown files on disk for external editors, and local stdio MCP.

## Decision

1. **Two modes for native apps.**
   - **Full mode** is the current design: a local host, a local ledger, and the device as a peer.
   - **Remote mode** runs no local host. The app is a client of the host inside `deve serve`.
   - The mode is chosen per repository when connecting. The welcome screen offers both and states the trade-offs.

2. **One client protocol, two transports.**
   - The UI reaches a host only through the client protocol: commands, events and error codes.
   - Local IPC (Unix socket or named pipe) and remote WebSocket are two transports of the same protocol, with the same commands, events and error codes. This extends acceptance gate A4.
   - The client side lives in one crate shared by desktop, Android and, later, a self-drawn browser client.
   - Phase 2 designs the IPC protocol with this in mind, so remote mode needs no second command set.

3. **What remote mode drops and keeps.**
   - Not run on the device: the redb ledger, the watcher, Markdown projection, peer sync, the archive, and a local CLI/MCP host.
   - Kept: the editor model and rendering, and the materialized state of open documents.
   - History, anchors, playback and attribution come from the server on demand. They are cached in memory only, with a bounded size.

4. **Identity.**
   - On first connect, the device generates a device key in the OS keychain (Android Keystore on Android) and signs its own ops, as a full-mode device does.
   - The account and password authenticate the session and gate the registration request. They never authorize an op by themselves.
   - Until the owner approves the device from an already registered device, the client is read-only.
   - Server co-signing (signer ≠ author) is not used for native remote mode. It stays an O8 option for browsers.

5. **Disconnection.**
   - When the connection drops, documents become read-only and a banner says so.
   - Ops already signed but not yet acknowledged stay in memory. They are resent on reconnect, and resending is idempotent because `OpId` is the hash of the canonical encoding.
   - Closing a window with unacknowledged ops asks first.
   - v1 has no on-disk outbox, so remote mode keeps its "no local ledger" property. A small persistent outbox is a possible later addition.

6. **Parity.**
   - Available in remote mode: editing, live rendering, review and partial adoption, history and anchors, playback, per-actor undo, search, plugins and settings.
   - Unavailable, and greyed out with the reason shown:
     - files for external editors (no local projection) and "reveal in file manager";
     - local agents over stdio MCP (they use the server's HTTP MCP instead);
     - offline editing.

7. **Switching.**
   - Remote → full starts a full sync into a new local repository.
   - Full → remote closes the local host for that repository. Local data stays until the user removes it with the existing remove-repository flow.

8. **Transport security.**
   - The server URL must be HTTPS, except for loopback addresses.
   - Remembered credentials go to the OS keychain.
   - Session tokens are short-lived, and the device key is what makes writes attributable.

## Consequences

- The Phase 5 client API must serve materialized documents, history pages and review data to clients, not only sync.
- Proposed acceptance gates for remote mode, landing with the desktop shell (Phase 6) and with Android (Phase 8):
  - a remote desktop client edits through WS, and its ops carry its own device signature and the right author;
  - cutting the network mid-edit makes documents read-only, and reconnecting resends each pending op exactly once;
  - the same command returns the same error code over IPC and WS;
  - peak RSS and disk use of remote mode are measured against full mode on the same document set.
- UI reference boards:
  - D11: connect form with the mode choice;
  - D12: remote chrome and the info popover;
  - D8 ⑤: disconnected state;
  - D16 ⑥: closing with unsent edits.
- Risks:
  - History and playback depend on server latency.
  - Server load grows with remote clients.
  - Users may expect offline editing; the welcome screen states that remote mode needs a connection.

## References

- docs/architecture.md §4 (signer and author), §5 (process model), §7 (identity), §9 (platforms)
- docs/roadmap.md Phases 2, 5, 6, 7, 8
- docs/adr/0019-peer-symmetric-sync-and-sealed-compaction.md
- docs/adr/0020-self-drawn-native-clients.md
- docs/research/2026-11-18-decision-log.md (D25, O8)
- docs/research/2026-11-ui-reference/inventory.md (D8, D11, D12, D16)
