# 0019. Peer-symmetric sync, sealed compaction epochs, cold archive

- Status: Accepted. The parts on epochs, the cold archive and compaction between named versions are superseded by [ADR 0028](0028-deleting-old-history.md) (2026-12-29).
- Date: 2026-11-18

## Context

Deployment is server-first, but serverless LAN-only peer-to-peer use must also work. Full history must be preserved, yet raw op logs grow quickly; named anchors bound that growth. Discarding source history is irreversible and is safe only on causally stable regions, which needs a known membership; offline peers break that assumption. The legacy FullPeer catch-up refused any source beyond 16,384 facts / 16 MiB.

## Decision

- Own sync and version-control protocol, peer-symmetric and transport-agnostic. The server is an always-on peer with extra roles (archive, relay, web hosting). NAT traversal is delegated to existing tools (Tailscale, frp, …). Git is a bridge (import / export / mirror), never authority.
- Named anchors are first-class and are the compaction boundaries.
- Two storage layers: the hot layer keeps anchors, net change between old anchors and recent raw ops; the cold archive keeps every signed raw op (the server by default). Physical deletion exists only as a per-repository "forget" policy.
- Compaction epochs are sealed by the owner key. The server executes sealing; on LAN-only deployments the owner's device does. When the owner is absent, editing continues and only irreversible reclaim pauses.
- Offline rejoin: exact rejoin from the archive when reachable; otherwise a snapshot-rebuilt proposal that goes through review.

## Consequences

- Write membership and leases must be explicit ledger facts; no time-based GC.
- Catch-up must page and resume.
- The compaction equivalence property (`docs/research/2026-11-crdt/report.md` §4.4 step 7) is an acceptance gate and a formalization target. Since D31 it gates rules version 2, which introduces epochs; rules version 1 keeps every signed original and reclaims nothing.

## References

- docs/research/2026-11-crdt/report.md (§4, §6.1–6.3)
- docs/research/2026-11-crdt/notes/tree_and_p2p_sync.md
- docs/research/2026-11-18-decision-log.md (D5, D6, D10, D15)
