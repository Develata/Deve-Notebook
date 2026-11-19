# 0022. Projection dialect: standard Markdown, byte-faithful files

- Status: Proposed
- Date: 2026-11-19
- Revision: r2. The first draft was revised after a GPT-6.2 adversarial review that raised 19 findings; the review is preserved in `docs/research/2026-11-19-adr0022-codex-review.md`.

## Context

The ledger is the only authority, and Markdown files are its projection (`docs/architecture.md` §2, invariants 1 and 7). Humans, AI agents, Git and other editors read those files directly, so the files are the product's outward contract. Nothing pins that contract down yet:

- **What the legacy system defined.**
  - It forbade proprietary syntax in the projection (legacy `docs/plan/02_positioning.md`, "No Proprietary Format").
  - It forbade injecting IDs or metadata into user Markdown (`docs/plan/03_storage/authority.md` §2.5, "Zero Injection").
  - It showed unsupported syntax as plain text (`docs/acceptance-cases/03_rendering.md`, RENDER-WHITELIST-001).
- **What it left open or contradicted.**
  - It never defined byte fidelity: line endings, BOM, encoding, Unicode normalization and the trailing newline are all absent from the docs.
  - Its code treated CRLF-only drift as "no change" (legacy `crates/core/src/sync/pending_content.rs`, `equivalent_reconciled_content`).
  - It left contradictions: export filtering of `==highlight==` and `<div>` (TECH-002), "filtered" versus shown-as-text HTML (RENDER-BLOCK-001), and private `asset://` / `doc://` link schemes (legacy `docs/plan/17_tech_stack.md` §2).
- **Competitors.** Obsidian, Logseq, Joplin and SilverBullet write app-specific syntax or machine state into files. Obsidian's help says its wikilinks, comments and highlights may show as plain text in other apps, and that its block references do not work outside Obsidian (`docs/research/2026-11-19-competitor-survey.md` §1).
- **Engineering constitution.** It asks to keep compatibility with long-stable, widely accepted foundations before building our own (owner's constitution §1.5, §3.1–3.5; legacy `docs/plan/00_engineering_constitution.md` §3–4). It also asks for failure paths, verification and version responsibility up front (§7). CommonMark, as rendered across the Git ecosystem, is such a foundation; per-app dialects are not.
- **Math.** Math is first priority, and AI output uses `\(…\)` and `\[…\]` heavily (D21).

## Decision

### 1. Files carry only document text

- **Byte equality.** After each successful publish of `(DocId, Frontier F)`, the file's bytes equal the document text at `F`, byte for byte.
- **No machine state generated.** The app never generates machine state into a Markdown file:
  - IDs, authors or timestamps;
  - hidden markers, or zero-width and control characters the system inserts;
  - appended metadata or baked output;
  - private URI schemes.
- **User text is kept.** Text the user or another tool wrote is document text and is preserved, even if it contains such characters or schemes.
- **Front matter.** User front matter has no system meaning.

### 2. No normalization, in either direction

- **Preserved exactly:**
  - line endings (LF, CRLF, CR, mixed);
  - a leading BOM;
  - the Unicode normalization form;
  - tabs;
  - NUL and other control characters;
  - the trailing newline or its absence;
  - YAML layout.
- **Line breaks.** A line break is LF, CR or CRLF (CommonMark 0.31.2 §2.1). U+2028, U+2029 and NEL are ordinary characters in the parser, the editor model and diffing. With ropey this means the `cr_lines` feature without `unicode_lines`.
- **NUL.** CommonMark replaces U+0000 with U+FFFD for parsing (§2.3). That replacement exists only in derived views and maps back to the original range. The source view shows control characters distinguishably.
- **External edits.** An external edit that changes only line endings is a real edit.
  - Ingestion aligns the new bytes against the text at the last successfully written Frontier.
  - It expresses the change as insertions and deletions of CR and LF characters.
  - Every unchanged character keeps its identity.
  - If alignment is ambiguous (for example, duplicate lines), the change becomes a candidate branch (architecture §6).
- **Generated line breaks.**
  - An Enter always adds exactly one logical line break. It inserts the document's preferred separator: the document's first line break, or LF if it has none.
  - If that separator would merge with an adjacent CR or LF into a single break, it inserts CRLF instead. Example: a preferred CR typed just before an existing LF would otherwise merge with it.
  - The rule reads the command's edit base. Pasted and external input keep their own bytes.

### 3. Which files are documents

- **Candidates.** A document candidate is a regular file whose extension is `.md` (ASCII case-insensitive) and that is not ignored. Ignore rules are fixed in Phase 3. Other files are not documents; attachments need a separate decision.
- **Encoding.** A candidate must be valid UTF-8 in its entirety.
  - There is no transcoding.
  - The check cannot infer the encoding a file was authored in. For example, UTF-16LE without a BOM can decode as valid UTF-8 containing NULs, and is then accepted as text.
- **Failure path.**
  - **New non-UTF-8 file.** It is not ingested, it stays untouched, and it is reported with a stable error code.
  - **Tracked file that becomes non-UTF-8.** This includes bytes swapped out during an atomic publish (architecture §6).
    - The original bytes are preserved, in place or in the backup path, and zero Ops are created.
    - The document keeps its DocId and its pending version.
    - Its projection pauses with a locatable stable error.
    - Projection resumes when the file changes back to valid UTF-8 or on explicit recovery.

### 4. Dialect v1

The dialect is defined by specifications, not by parser flags; comrak is the current adapter. Its base is CommonMark 0.31.2 plus these named GFM extensions: tables, task list items, strikethrough and extended autolinks. The base is not GFM 0.29 as a whole spec, because 0.31.2 changed rules such as HTML comments and 0.31.2 governs.

**Generation set G.** These are the only forms that app commands, templates and edits emit:

- CommonMark block and inline constructs, except raw HTML.
- GFM tables and strikethrough `~~`.
- Task items `- [ ] ` and `- [x] ` (lowercase `x`).
- Footnote references `[^label]` with their definitions.
- Math: `$…$` inline and `$$…$$` display, with `$$` on its own lines (D21).
- The five GitHub alerts as a top-level blockquote.
- YAML front matter, following the rules below.
- Fenced code with an info string.
- Links and images by relative path or `http(s)` URL.

**Recognition set R.** This is what the renderer gives meaning to:

- **CommonMark.** All CommonMark 0.31.2 syntax at the parse level.
- **GFM.** The GFM extensions above. Task markers `[x]` and `[X]` count only when followed by whitespace.
- **Footnotes.** A footnote reference with no definition stays literal text.
- **Math:**
  - `$…$` and `$$…$$`, under Pandoc's `tex_math_dollars` rules;
  - `` $`…`$ `` and ```` ```math ````;
  - `\(…\)` and `\[…\]` (D21).
- **Alerts.** The five types, case-insensitive, recognized only in a top-level blockquote whose first line is the marker. GitHub does not nest alerts. Other types, and nested alerts, render as plain blockquotes.
- **Mermaid.** ```` ```mermaid ```` fences get a diagram preview (ADR 0021). Fences with other info strings are code.
- **Front matter.**
  - Opening: an optional BOM, then a first line exactly `---`.
  - Closing: the earliest following line that is exactly `---` or `...`. Lines may end in LF, CR or CRLF, and the block may be empty.
  - Unclosed: the block is not front matter and is shown as text.
  - Invalid YAML: shown as source.
  - Field edits on ambiguous front matter emit no edits.
  - comrak 0.59's `split_off_front_matter` prefers a later CRLF closing line and does not accept CR, so the adapter recognizes front matter itself.
- **Raw HTML.**
  - Only `<br>` (case-insensitive; `<br>`, `<br/>` or `<br />`, with no attributes) and closed HTML comments take effect. Comments are hidden in live and preview views.
  - An unclosed comment, and all other HTML, is shown as literal source.

**Everything else** is stored verbatim and shown as literal text. That covers wikilinks, `==highlight==`, `%%comments%%`, block IDs, unknown extensions and the like. Standard CommonMark interpretation still applies inside it: for example, `[[Note]]` next to a `[Note]: x` definition contains a link, as in any CommonMark renderer.

**Parse layer and view layer are separate.** Parse results are checked against the specifications. The product's safe view is a separate layer, and each place where it deviates from the specifications' HTML output is listed case by case. For example, raw HTML is shown as text there.

### 5. Visibility and activation

- **Review sees hidden content.** Review, history and diff views show the source of every changed range, including content that the rendered view hides or drops: closed comments, table cells beyond the header width, and collapsed content.
- **Reveal in live views.** Live views offer a keyboard-accessible reveal, including in read-only views.
- **One activation policy.** It covers Markdown links, autolinks, images, and math `\href` / `\url`:
  - `http`, `https`, `mailto` and relative paths activate, and only on an explicit gesture (legacy RENDER-LINK-001).
  - Any other target is shown but cannot be activated.
  - Remote resources are not fetched automatically.
- **Failing widgets.** A recognized construct that fails to render, such as malformed math or a broken diagram, shows its editable source with an error mark. It creates no text Op, and other blocks render normally.

### 6. App edits are minimal, target-state intents

- **Edit shape.** A command that changes syntax is a target-state intent against a base Frontier. Examples: `set_checked(true)`, delimiter conversion, a front-matter field edit.
  - Its allowed edit ranges are determined from the intent before it runs.
  - It never re-serializes a document or its YAML through an AST printer.
- **Idempotence.**
  - A retried request lands once (A1).
  - Re-issuing the same target-state intent on the resulting text emits no edits.
  - A toggle is two different intents, not one idempotent command.
- **Concurrency.** Concurrent edits to the same marker merge under the CRDT and are flagged as an overlap for review (D3). One such outcome is `[xx]`. The dialect does not repair it.
- **Delimiter conversion.**
  - It converts a formula only if the result re-parses, in its original context, as math of the same kind with identical content. Otherwise the source is left unchanged and the position is reported.
  - Examples of skipped formulas: `\(x\)2`, because a closing `$` followed by a digit is not math; and `\( x \)`, because of the inner spaces.
  - The equals-line join step passes the same check, including lone `=` lines that would otherwise become setext underlines (kivikakk/comrak#880).

### 7. Changing the dialect

- **What needs a new ADR and dialect version.** Any change to G or R, to parse precedence, or to visibility or activation semantics.
- **New syntax.** It must meet all five criteria in survey §1.2:
  - it is documented by a specification, or by at least two of GitHub, GitLab and Pandoc;
  - it does not change the meaning of existing CommonMark, and stays visible where unsupported;
  - it is readable without app-specific resolution rules;
  - the adapter supports it and it passes the conformance corpus;
  - it stores no machine state in the file.
- **Exceptions accepted in v1:**
  - `$` math, footnotes and front matter pass these criteria only in part (survey §1.2). They are admitted for their ubiquity.
  - `\(…\)` recognition reinterprets CommonMark's escaped parenthesis. D21 admits it, and files converge on `$` through the conversion command.
- **History and rollback.** History is rendered with the current dialect. Ops are text, so rolling the dialect back is a software rollback, not a data migration.

### 8. The dialect is independent of the ledger

Ops store text. The dialect governs rendering and generation only. Op v1 carries no dialect version, and changing the dialect never changes the Op format.

## Consequences

Gates. Each one is an asserting test that fails with a non-zero exit. The cases in `docs/research/2026-11-19-competitor-bench/` are seed inputs, not gates.

- **Parse conformance (Phase 6a).**
  - CommonMark 0.31.2 spec examples and the named GFM extension examples, checked at the parse level.
  - The view layer's deviations listed case by case.
- **View cases (Phase 6a).**
  - Each row of survey §1.1.
  - The legacy cases RENDER-BLOCK-001, -INLINE-001, -WHITELIST-001, -RICH-001, -RICH-003, -RICH-004, -LINK-001 and -OUTLINE-001, rewritten.
  - Nested and unknown alerts; `[X]`; a footnote reference with a missing definition; a wikilink beside a reference definition.
  - An unclosed comment; an overflow table cell visible in diff; NUL distinguishable from a real U+FFFD.
  - A failing diagram and malformed math showing their source.
  - `javascript:` links not activatable, including through `\href`.
- **File bytes (Phase 3).** Each check reads the real on-disk bytes.
  - **Arbitrary valid UTF-8.** Covers CR, CRLF, mixed endings, BOM, NFD, NUL, U+2028, U+2029, NEL, tabs, and no trailing newline. After publish and a host restart: the bytes are equal, there are zero Ops, and the Frontier is unchanged.
  - **Non-UTF-8.** Covers a new file, and a tracked file that turns non-UTF-8 in four ways: at first scan, by a crash after the swap, by a write through an old file descriptor, and by later recovery to UTF-8. The bytes are preserved, there are zero Ops, a stable error is reported, and projection resumes after the fix.
- **Line-ending ingestion (Phase 3).**
  - Conversions between LF, CR and CRLF in every direction, mixed endings, and a trailing newline added or removed.
  - The resulting Ops are only CR or LF insertions and deletions. Every other character keeps its `(ID, value, author)`.
  - Ambiguous alignment produces a candidate branch.
- **Enter rule (Phase 6a).** In `a\rb\nc`, an Enter between `b` and the LF adds exactly one logical line break.
- **Edits (Phase 4 for commands, 6a for UI).**
  - For each syntax-changing command:
    - **Allowed ranges.** The ranges come from the intent, and every other character keeps its `(ID, value, author)`.
    - **Clients.** Tested with emoji and with a UTF-16 client.
    - **Retries.** A retried request lands once.
    - **Same intent twice.** A repeated target-state intent emits no edits.
  - Two actors issuing `set_checked` concurrently are flagged as an overlap.
  - Delimiter conversion skips `\(x\)2` and `\( x \)` and reports them.

Other consequences:

- **Editor line model.** It uses CommonMark line breaks.
- **Live rendering.** ADR 0021 works inside R, and hiding or revealing syntax never changes bytes.
- **Resolved legacy contradictions:**
  - Markdown source export never filters or rewrites user content.
  - Raw HTML outside the allowlist is shown as text.
  - The app never generates private schemes.
- **Follow-ups this ADR does not decide:**
  - Attachments and images: must be referenced by relative path.
  - Link-to-ID binding and rewriting links on rename (survey R3). That decision must define what happens when a target is renamed and its old path is reused, when a bound target disappears, when a target is ambiguous, and when two devices disambiguate case collisions differently.
  - The repository macro file for math (survey R4).
  - The exact ignore syntax (Phase 3).
- **comrak.** 0.59 shifts source positions after a leading reference definition, and 1.0.0-rc.1 fixes it (`docs/research/2026-11-19-stickymd-sharing.md`). Live rendering needs exact positions, so O5 should move to comrak 1.0 once it is stable.
- **On acceptance.**
  - `docs/architecture.md` §2 gains an invariant: "After each successful publish, a projected file contains only the document text at that Frontier, byte for byte; no machine state, no normalization."
  - Its §6 takes the non-UTF-8 failure branch and the line-ending ingestion rule.
  - The roadmap's Phase 3, 4 and 6a gates take the checks above.

## References

- docs/architecture.md (§2, §4, §6)
- docs/adr/0017-signed-op-dag-ledger-with-published-crdts.md
- docs/adr/0021-live-render-editor-mode.md
- docs/research/2026-11-19-competitor-survey.md (§1)
- docs/research/2026-11-19-stickymd-sharing.md
- docs/research/2026-11-19-competitor-bench/
- docs/research/2026-11-19-adr0022-codex-review.md
- docs/research/2026-11-18-decision-log.md (D21)
- docs/plan/10_rendering.md, docs/plan/03_storage/authority.md (§2.5), docs/acceptance-cases/03_rendering.md, docs/acceptance-cases/12_tech_release.md (legacy behaviour inventory)
- legacy/v0: docs/plan/00_engineering_constitution.md, docs/plan/02_positioning.md, docs/plan/17_tech_stack.md
- https://spec.commonmark.org/0.31.2/ , https://github.github.com/gfm/ , https://pandoc.org/MANUAL.html#extension-tex_math_dollars
