# 0018. Agents as first-class actors

- Status: Accepted
- Date: 2026-11-18

## Context

A primary use case is AI agents and humans editing the same notebook at nearly the same time. That needs to know who wrote what, to undo one actor's work amid others' edits, and to review agent work before it lands. The legacy system built an in-core AI chat and agent bridge instead.

## Decision

- Every operation is attributed to an authenticated actor: a human, a named agent, the external editor, a plugin, or a peer.
- Must-have capabilities: per-change attribution, per-actor undo, and agent edits on a branch → human review → merge (including partial adoption).
- Agents reach the notebook through a native MCP server and a CLI, both open to agents, plus a skill document for agents.
- AI chat leaves the core and becomes a plugin with user-configured model APIs, offering chat and agent capabilities.

## Consequences

- Actor identity, capability scoping and default-to-proposal behaviour for agents are core concerns, not UI features.
- MCP, CLI and the client protocol must expose the same operations; how they stay in sync is an architecture choice (`docs/architecture.md` §6, proposed: one command catalog).
- The AI chat plugin is an extension delivered after the core and agent surfaces (`docs/roadmap.md` Phase 9).

## References

- docs/architecture.md (§6)
- docs/research/2026-11-crdt/notes/file_ingest_and_agent_collab.md
- docs/research/2026-11-18-decision-log.md (D4, D9, D11)
