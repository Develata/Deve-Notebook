# 0019. Peer-symmetric sync, sealed compaction epochs, cold archive

- Status: Accepted. The parts on epochs, the cold archive and compaction between named versions are superseded by [ADR 0028](0028-deleting-old-history.md) (2026-12-29).
- Date: 2026-11-18

## Context

Deployment is server-first, but serverless LAN-only peer-to-peer use must also work. Full history is kept by default, yet raw op logs grow quickly. Discarding source history is irreversible and is safe only on causally stable regions, which needs a known membership; offline peers break that assumption. The legacy FullPeer catch-up refused any source beyond 16,384 facts / 16 MiB.

## Decision

- Own sync and version-control protocol, peer-symmetric and transport-agnostic. The server is an always-on peer with extra roles (relay, web hosting). NAT traversal is delegated to existing tools (Tailscale, frp, …). Git is a bridge (import / export / mirror), never authority.
- Named anchors remain first-class. [ADR 0028](0028-deleting-old-history.md) governs deletion past a named version and recovery when a device lacks history. The first release has no owner-sealed epochs or cold archive.
- Share by repository. A device can pause its own connections for one repository and catch up on resumption. Revoking a peer's grant stops sharing without taking back what it has received (D170).

## Consequences

- Write membership and leases must be explicit ledger facts; no time-based GC.
- Catch-up must page and resume.
- Equivalence with full history remains a formalization target and a first-release gate. Run it with different local starts and crash injection (ADR 0028, D167).

## References

- docs/research/2026-11-crdt/report.md (§4, §6.1–6.3)
- docs/research/2026-11-crdt/notes/tree_and_p2p_sync.md
- docs/research/2026-11-18-decision-log.md (D5, D6, D10, D15)
