# 0016. Rebuild on a new core; replace the legacy implementation

- Status: Accepted
- Date: 2026-11-18

## Context

At commit `85e6554f1` the legacy implementation had about 340k lines of tracked Rust, 186 top-level files under `scripts/` (280 including `scripts/lib/`), ~630 files under `docs/`, 97 `AGENTS.md` files and 4.3k lines of CI YAML, before any release. Two independent audits (Claude and GPT-6.2, `docs/research/2026-11-architecture-audit/`) found the same root causes: product scope far beyond the positioning, a core model that serializes edits instead of merging them, god objects split by line count rather than responsibility, test assembly that differs from production, and a governance layer (baseline TSVs with ~6.5k text-must-appear rules) that pins source text and taxes every refactor. No real user data exists in the legacy system.

## Decision

- Treat the re-architecture as its own long-running project, driven mainly by agent self-iteration with owner-made skeleton decisions.
- Build a new core and replace the legacy implementation directly: no migration layer, no recovery-baseline phase, no fixes to legacy data-safety bugs. Those bugs become acceptance invariants of the new core (`docs/architecture.md` §10).
- Target platforms: native Windows, macOS, Linux and Android; iOS and iPadOS (amended 2026-12-17, D58, which replaces D14's "no iOS": Phase 8 ships an iOS/iPadOS client alongside Android; amended 2026-12-24, D111: with the whole engine on the device from its first version); a server deployment reachable from a browser over the internet; Docker Compose deployment.
- Update the documents under `docs/` progressively as each roadmap phase lands (`docs/roadmap.md`, docs track), instead of freezing or discarding them wholesale.

## Consequences

- Breaking changes and outright deletion of legacy code are allowed; when and how legacy code leaves `main` is decided in roadmap Phase 0 with explicit owner approval.
- Under the early-delete option a capability is unavailable on `main` until the new stack reaches it; under coexistence the legacy app stays usable. `docs/roadmap.md` states what is usable at each phase.
- Legacy docs (`docs/plan/`, `docs/features/`, `docs/acceptance-cases/`, `docs/registry/`, `docs/overview/`) describe the legacy system until rewritten or retired by the docs track.

## References

- docs/architecture.md
- docs/roadmap.md
- docs/research/2026-11-18-decision-log.md (D1, D13, D14, D17, D58)
