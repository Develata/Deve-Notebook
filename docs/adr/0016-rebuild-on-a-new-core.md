# 0016. Rebuild on a new core; replace the legacy implementation

- Status: Accepted
- Date: 2026-11-18

## Context

The legacy implementation reached about 340k lines of Rust, 187 scripts, ~630 docs files, ~50 `AGENTS.md` files and 4.3k lines of CI YAML before any release. Two independent audits (Claude and GPT-6.2, `docs/research/2026-11-architecture-audit/`) found the same root causes: product scope far beyond the positioning, a core model that serializes edits instead of merging them, god objects split by line count rather than responsibility, test assembly that differs from production, and a governance layer (baseline TSVs with ~6.5k text-must-appear rules) that pins source text and taxes every refactor. No real user data exists in the legacy system.

## Decision

- Treat the re-architecture as its own long-running project, driven mainly by agent self-iteration with owner-made skeleton decisions.
- Build a new core and replace the legacy implementation directly: no migration layer, no recovery-baseline phase, no fixes to legacy data-safety bugs. Those bugs become acceptance invariants of the new core (`docs/architecture.md` §8).
- Target platforms: native Windows, macOS, Linux and Android (no iOS); a server deployment reachable from a browser over the internet; Docker Compose deployment.
- Update the documents under `docs/` progressively as each roadmap phase lands (`docs/roadmap.md`, docs track), instead of freezing or discarding them wholesale.

## Consequences

- Breaking changes and outright deletion of legacy code are allowed; when and how legacy code leaves `main` is decided in roadmap Phase 0 with explicit owner approval.
- Until the new stack reaches each capability, that capability is unavailable on `main`; `docs/roadmap.md` states what is usable at each phase.
- Legacy docs (`docs/plan/`, `docs/features/`, `docs/acceptance-cases/`, `docs/registry/`, `docs/overview/`) describe the legacy system until rewritten or retired by the docs track.

## References

- docs/architecture.md
- docs/roadmap.md
- docs/research/2026-11-18-decision-log.md (D1, D13, D14, D17)
