# 0021. Live rendering (WYSIWYG) as the default editor mode

- Status: Accepted
- Date: 2026-11-19

## Context

The native clients inherit StickyMD's three editor modes: source, split, and preview. WYSIWYG live rendering — Markdown and math rendered in place while the user types, in the style of Typora or Obsidian's live preview — was already the legacy product's first priority (its "Hybrid Decoration", `docs/plan/10_rendering.md` on branch `legacy/v0` and still under `docs/plan/` as behaviour inventory), and users are expected to use it primarily. The edited artifact must stay plain Markdown source (ADR 0017: the ledger edits the Markdown text; `docs/architecture.md` §1 rules out a rich-text model).

## Decision

- Live rendering is the first-priority and default editor mode. Headings, emphasis, lists, links, code and math (RaTeX) render in place; the raw syntax of the line or block under the caret or selection is revealed so it can be edited. Source, split and preview remain as secondary modes.
- Carry over the legacy Hybrid Decoration rules as the starting behaviour: inactive regions hide syntax markers; block math, Mermaid and tables show a derived companion preview below their source while the caret is inside; headings keep their level's line height whether their syntax is revealed or hidden.
- Live rendering is a view over the same text model and the same operations as source mode. It introduces no rich-text document model and no second persisted representation.

## Consequences

- The editor needs block-level dirty regions, viewport-only layout, a document-level height index and a formula cache, so that live rendering meets the same gates as source mode (the competitor survey measured a full comrak parse of 100k characters at about 1 ms; the cost is after parsing — `docs/research/2026-11-19-competitor-survey.md` §2.1–2.2): real Pinyin composition, and p99 event-to-present ≤ 16.7 ms when typing and scrolling a 100k-character document.
- Caret, selection, IME composition range, the attribution gutter and diff overlays all need a mapping between source offsets and rendered positions, including across revealed and hidden syntax.
- A live-render spike runs before the Phase 6a editor interface is frozen (`docs/roadmap.md` Phase 6). As the default mode, its gates are the primary editor gates, and it is the largest single item of Phase 6 work.

## References

- docs/roadmap.md (Phase 6)
- docs/plan/10_rendering.md (legacy Hybrid Decoration, behaviour inventory)
- docs/research/2026-11-ui-reference/inventory.md
- docs/research/2026-11-18-decision-log.md (D20)
- docs/research/2026-11-19-competitor-survey.md (§2.1–2.2; its R9 ordering — live preview after the three-mode gates — is superseded by D20, its technique is adopted)
