# Handoff: live-render spike, stage A — design study (read-only)

> Historical record. For current scope and status see [work/6a-render.md](../../work/6a-render.md).

## Goal

Deve-Notebook's editor makes WYSIWYG live rendering its default mode (ADR 0021, D20): Markdown and math render in place, the element under the caret shows its source, and the edited artifact stays plain Markdown. Its gates are the primary editor gates: real Pinyin composition, and p99 event-to-`present` ≤ 16.7 ms when typing and scrolling a 100,000-character document, in live and source modes, and in the paged view (D60). The live-render spike must answer, before Phase 6a freezes the editor interface, how to meet those gates and how source offsets map to rendered positions. The owner decided the spike starts now, in parallel with the main line (D59, D63). Stage A is this study: produce the spike's design and measurement plan, so stage B can build only what answers the open questions.

## Read first

In `~/gitclone/Deve-Notebook` (at `0a74f0089`):
- `docs/adr/0021-live-render-editor-mode.md`, `docs/adr/0020-self-drawn-native-clients.md`, `docs/adr/0026-embeddable-editor-and-renderer.md`;
- `docs/roadmap.md`, Phase 6 (the spike entry and the gates);
- `docs/architecture.md` §5 and §9 (crate boundaries; the composition protocol);
- `docs/research/2026-11-19-competitor-survey.md` §2.1–2.2 (comrak timings; CM6, Zed, lezer techniques) and `docs/research/2026-11-19-stickymd-sharing.md` (what to port from StickyMD and what only to reference);
- `docs/plan/10_rendering.md` (the legacy Hybrid Decoration rules, the starting behaviour);
- `experiments/ui-spike/SPEC.md` (the M2 latency method and the 100k corpus);
- `docs/research/2026-12-17-desktop-probe/step1-stickymd-evidence.md` §4–6 (measured latency; composition semantics);
- decision log entries D20, D21, D22, D57–D60, D64, D65.

StickyMD at `~/gitclone/StickyMD` (`7264efc`, read-only): `crates/stickymd-render/` (source, preview, math) and how its desktop shell drives layout and present.

Do **not** read `docs/research/2026-12-17-live-render-spike/claude-positions.md`; it is kept for a later comparison.

## Questions

1. **Pipeline.** Text → blocks → per-block render (hidden markers, replaced widgets such as math) → layout of the viewport only → document height index. For each stage: data structure, what is invalidated by an edit, cost per keystroke on 100k characters, and memory. Is full comrak re-parsing per keystroke acceptable (about 1 ms here, about 4.8× slower on the survey's Windows machine), and when is incremental block parsing needed?
2. **Mapping.** Source offset ↔ rendered position for the caret, selections spanning rendered and revealed blocks, the composition range, the attribution gutter and diff overlays. How fine must it be inside a rendered block? How do reveal and hide (which change a block's height) keep the view stable (scroll anchoring)?
3. **Composition.** How a preedit enters layout without entering the text, in live mode and across a page break (D60); what the editor needs from the composition protocol.
4. **Layout engine.** cosmic-text per block versus a custom layout cache keyed by content; what StickyMD's experience shows; memory per visible block.
5. **Math.** The formula cache key and invalidation (macros, numbering, font size); cost when a formula-dense section scrolls into view.
6. **Paged view.** Which parts of the spike also serve page breaking (D60), and whether the spike should measure the paged view now or leave it to 6a.
7. **Prior art.** CodeMirror 6 (viewport, HeightMap, replace decorations, atomic ranges), Zed (DisplayMap layers, SumTree, line layout cache), Typora and Obsidian Live Preview behaviour, and any other relevant source. Cite primary sources (code, docs) with links; mark what you verified in source versus what you infer.

## Deliverable

A design note in Chinese:
- the recommended pipeline and data structures, with the reasoning and the alternatives rejected;
- the stage B spike: its scope (the smallest build that answers the open questions), where it lives (under `experiments/`, outside the main workspace), what it reuses from StickyMD and how (no edits to StickyMD), and its acceptance;
- the measurement plan: scenarios (typing mid-document, caret movement, composition, scrolling, reveal/hide, a formula-dense region, first key after idle reported separately per D65), corpus `experiments/ui-spike/corpus/doc-100k.md`, method as in the UI spike's M2, and pass criteria;
- the draft 6a interface questions the spike answers, and those it cannot;
- risks, and the decisions the owner must make.
Distinguish what you verified, what you infer, and what is unverified.

## Constraints

Read-only: modify nothing in either repository; no build is needed. Web search is allowed for prior art; send no private information.
