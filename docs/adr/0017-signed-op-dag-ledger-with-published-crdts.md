# 0017. Signed op-DAG ledger with published CRDT algorithms

- Status: Accepted
- Date: 2026-11-18

## Context

History must be preserved, and several humans and AI agents must edit the same Markdown documents concurrently, peer to peer. The legacy ledger serialized writes per repository and merged branches with line-based three-way merge that asks the user to pick hunks; in Markdown a paragraph is usually one line, so the conflict granularity is a paragraph. A survey (Claude, five tracks) and an independent survey (GPT-6.2) reached the same recommendation (`docs/research/2026-11-crdt/`). No Rust CRDT library fits as the authority: Loro merges commit boundaries and its shallow snapshots reject pre-cut forks; Automerge keeps all history and has high load peaks; yrs records no causal parents or deleter; diamond-types has a single maintainer, its crates.io release dates from 2022 and its newer `master` is unpublished (still receiving commits in 2026), and it has no tree, undo or compaction support.

## Decision

- The authority is the project's own append-only ledger: signed (ed25519), hash-linked operations with causal parents, actor, capability reference and group/intent id. Everything else (text, tree, Markdown files, indexes) is derived and rebuildable.
- Text: Eg-walker-style event-graph replay with FugueMax ordering for concurrent inserts at the same position (the only order proven maximally non-interleaving and unique; a Lean 4 certificate exists in fplaunchpad/sal, semantic audit still open there).
- File tree: the Kleppmann et al. 2021 move operation.
- The sync layer merges automatically and deterministically. Conflicts are a review-layer concern: agents propose on branches; a stale base is rebased or redone, not resolved hunk by hunk.
- Loro is used only as a test oracle, never as the authority. The fallback materializer that the report's §6.5 left open is withdrawn (amended 2026-11-22, D28): Loro 1.18.0 orders concurrent inserts like plain Fugue, not FugueMax (`docs/research/2026-11-22-loro-fuguemax-diff.md`). Loro therefore serves as an oracle only on histories where FugueMax and plain Fugue agree.
- Undo of a delete restores the original element (un-delete); a character stays hidden until every concurrent delete of it is undone.
- External editor saves are ingested as ops from a baseline-anchored diff (actor = external editor; its text parents are `F_B`, the version of which the saved text is taken for an edit (ADR 0022 §2), and positions are interpreted there; authorization dependencies are carried separately — `docs/architecture.md` §4); overlaps are flagged for review, and a save whose version cannot be told, or whose ambiguity a concurrent change makes matter, goes to a candidate branch (amended 2026-12-25, D125).

## Consequences

- In-house work: the ledger format and validation, branches/review/partial adoption (with adoption receipts), persistent per-actor undo, external-file ingestion, compaction (ADR 0019).
- The op format carries a rules version and is frozen only after the Phase 1b gates pass: spikes 1 and 2, the format-affecting spike 5 cases, and the format checklist in `docs/architecture.md` §4 (text parents vs authorization dependencies, deterministic validity, signer vs author, repository/target binding, canonical encoding, character identity, position units, version-monotonic dependencies). Amended 2026-11-22 (D31): rules version 1 does not contain the epoch protocol; spike 3 (compaction equivalence) gates rules version 2, which introduces it, and must pass before the first release.
- Formalization effort goes to compaction equivalence and undo semantics, where no existing proof applies.

## References

- docs/research/2026-11-crdt/report.md (§3, §5, §6.4–6.7)
- docs/architecture.md
- docs/research/2026-11-18-decision-log.md (D2, D3, D12, D15, D28, D31, D125)
- docs/research/2026-11-22-loro-fuguemax-diff.md (Loro versus FugueMax, Phase 1a W5)
