# 0021. Live rendering (WYSIWYG) as the default editor mode

- Status: Accepted
- Date: 2026-11-19

## Context

The native clients inherit StickyMD's three editor modes: source, split, and preview. WYSIWYG live rendering — Markdown and math rendered in place while the user types, in the style of Typora or Obsidian's live preview — was already the legacy product's first priority (its "Hybrid Decoration", `docs/plan/10_rendering.md` on branch `legacy/v0` and still under `docs/plan/` as behaviour inventory), and users are expected to use it primarily. The edited artifact must stay plain Markdown source (ADR 0017: the ledger edits the Markdown text; `docs/architecture.md` §1 rules out a rich-text model).

## Decision

- Live rendering is the first-priority and default editor mode. Headings, emphasis, lists, links, code and math (RaTeX) render in place; the raw syntax of the line or block under the caret or selection is revealed so it can be edited. Source, split and preview remain as secondary modes.
- **A preview is not editable** (added 2026-12-26, D141). In a preview pane, the preview half of split included, the caret moves, text is selected and copied, and links open. It sends no edit, since an edit there could change source that is not shown.
- Carry over the legacy Hybrid Decoration rules as the starting behaviour: inactive regions hide syntax markers; block math, Mermaid and tables shown as whole source show a derived companion preview below their source while the caret is inside; headings keep their level's line height whether their syntax is revealed or hidden.
- **Tables** (added 2026-12-21, D82). A user setting chooses what a table reveals while the caret is inside it. The default is the cell under the caret: that cell shows its source and the rest of the table stays rendered. The alternative is the whole table's source with the companion preview below. The setting belongs to the view: it is never written into Markdown or the signed history.
- **Inline math** (added 2026-12-21, D83). While the caret is inside an inline formula whose source is shown, in a line of text or in a table cell, its rendered form floats just below the formula. The float takes no space in the layout, so the text below does not move. It follows the companion preview timing.
  - The float sits below the last visual line of the formula's source, or above the first when there is no room below. It keeps its side until it no longer fits. It takes no pointer input (added D84).
  - It is hidden while an IME composition is in progress and returns after the commit, so it never competes with the candidate window (added D84).
- **Math that does not fully render** (added 2026-12-21, D84). Math renders as much as it can. An unknown command is shown in red and the rest renders; open groups are closed for the rendering only; what still cannot be read is shown as red source. An error mark stays on the formula while anything in it was unknown, repaired or left out. The text is never changed. The rule holds with the caret inside or outside, and ADR 0022 §5 is amended to match.
- **A preview that cannot render at all** (added 2026-12-21, D84) keeps its last good result, dimmed and with the error mark, while the caret stays inside. Without one it shows a short error. After the caret leaves, the block shows its source with the error mark.
- **A selection that leaves one cell** (added 2026-12-21, D84) shows the whole table's source without a preview, whatever the table setting. The layout does not change while the pointer drags; it changes on release.
- **Companion preview timing** (added 2026-12-21, D82). The source always shows an edit at once. The companion preview follows it live but coalesced: the first change after a quiet period renders at once, further changes render at most once per short interval, and the last change is always rendered. It is not a trailing debounce, which would hold the preview still while the user types without a pause. The interval is one constant, short enough not to be felt, and is set in Phase 6a. This replaces the legacy timings (math and tables on every edit, Mermaid after 200 ms of quiet).
- Live rendering is a view over the same text model and the same operations as source mode. It introduces no rich-text document model and no second persisted representation.
- **Paged view** (added 2026-12-17, D60). A multi-row, multi-column paged view is a derived view over the same text, orthogonal to the live, source, split and preview modes, and editable in place (in a preview it is not, D141). It offers fixed paper, a column count, jump to page, pan, zoom and export. Changing the column count, zoom or pan only rearranges the pages; it never breaks them again. Page numbers are never written into Markdown or the signed history. The default paper, column count and zoom steps are set after trial use.

## Consequences

- The editor needs block-level dirty regions, viewport-only layout, a document-level height index and a formula cache, so that live rendering meets the same gates as source mode (the competitor survey measured a full comrak parse of 100k characters at about 1 ms; the cost is after parsing — `docs/research/2026-11-19-competitor-survey.md` §2.1–2.2): real Pinyin composition, and p99 event-to-present ≤ 16.7 ms when typing and scrolling a 100k-character document.
- Caret, selection, IME composition range, the attribution gutter and diff overlays all need a mapping between source offsets and rendered positions, including across revealed and hidden syntax.
- A live-render spike runs before the Phase 6a editor interface is frozen (`docs/roadmap.md` Phase 6). As the default mode, its gates are the primary editor gates, and it is the largest single item of Phase 6 work. Since D59 (2026-12-17) the spike runs in parallel with the main line from now.
- The paged view (D60) puts page breaking and page geometry in `deve-render`:
  - **Breaking.** Paragraphs and code break between visual lines. Tables break between rows and may repeat their header. Display math, images and Mermaid move whole to the next page, and are scaled down when larger than a page. No input makes an empty page repeat forever.
  - **Reflow** starts at the first affected block and stops where the following state matches the previous layout. Breaks far from the viewport are filled in in the background.
  - **Editing across a break.** A caret, selection or composition that spans a page boundary is still one text range.
  - **Export** to PDF lays out a frozen text version again.
  - **Gates.** Phase 6a checks breaking against a reference by differential tests, and the 100k-character p99 budget in the paged view. Each shell (Phases 6b, 7, 8) checks its operations.
  - The view stores no ink and gives pages no permanent identity.

## References

- docs/roadmap.md (Phase 6)
- docs/plan/10_rendering.md (legacy Hybrid Decoration, behaviour inventory)
- docs/research/2026-11-ui-reference/inventory.md
- docs/research/2026-11-18-decision-log.md (D20, D59, D60, D80, D82, D83, D84)
- docs/research/2026-12-17-embeddable-libraries/joint-record.md (the paged view, item 5)
- docs/research/2026-11-19-competitor-survey.md (§2.1–2.2; its R9 ordering — live preview after the three-mode gates — is superseded by D20, its technique is adopted)
