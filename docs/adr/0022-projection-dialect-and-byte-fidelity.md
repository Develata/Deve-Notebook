# 0022. Projection dialect: standard Markdown, byte-faithful files

- Status: Proposed
- Date: 2026-11-19

## Context

The ledger is the only authority, and Markdown files are its projection (`docs/architecture.md` §2, invariants 1 and 7). Humans, AI agents, Git and other editors read those files directly, so the files are the product's outward contract. Nothing pins that contract down yet:

- **What the legacy system defined.**
  - It forbade proprietary syntax in the projection (legacy `docs/plan/02_positioning.md`, "No Proprietary Format").
  - It forbade injecting IDs or metadata into user Markdown (`docs/plan/03_storage/authority.md` §2.5, "Zero Injection").
  - It showed unsupported syntax as plain text (`docs/acceptance-cases/03_rendering.md`, RENDER-WHITELIST-001).
- **What it left open or contradicted.**
  - It never defined byte fidelity: line endings, BOM, encoding, Unicode normalization and the trailing newline are all absent from the docs.
  - Its code treated CRLF-only drift as "no change" (legacy `crates/core/src/sync/pending_content.rs`, `equivalent_reconciled_content`), so the ledger and the file could differ.
  - It left contradictions: export filtering of `==highlight==` and `<div>` (TECH-002), "filtered" versus shown-as-text HTML (RENDER-BLOCK-001), and private `asset://` / `doc://` link schemes (legacy `docs/plan/17_tech_stack.md` §2).
- **Competitors.** Obsidian, Logseq, Joplin and SilverBullet write app-specific syntax or machine state into files. Obsidian's own help says its wikilinks, comments and highlights show as plain text elsewhere and its block references do not work outside Obsidian (`docs/research/2026-11-19-competitor-survey.md` §1).
- **Engineering constitution.** It asks to keep compatibility with long-stable, widely accepted foundations before building our own (owner's constitution §1.5, §3.1–3.5; legacy `docs/plan/00_engineering_constitution.md` §3–4). CommonMark and GFM, rendered by the Git ecosystem, are such a foundation; per-app dialects are not.
- **Math.** Math is first priority, and AI output uses `\(…\)` and `\[…\]` heavily (D21).

## Decision

**1. Files carry only document text.** A projected file's bytes equal the ledger's document text, byte for byte.

- The app never writes machine state into a Markdown file. That rules out document or block IDs, authors, timestamps, hidden markers, zero-width characters, appended metadata, baked query output and private URI schemes.
- Identity, attribution, link targets by ID and session state live in the ledger or the client.
- User front matter is document text with no system meaning.

**2. No normalization, in either direction.**

- **Preserved exactly:** line endings (LF, CRLF, CR, mixed), a leading BOM, the Unicode normalization form, tabs, the trailing newline or its absence, and YAML layout.
- **Ingest:** an external edit that changes only line endings is a real edit and is ingested as one.
- **Line breaks:** a line break is LF, CR or CRLF, as in CommonMark. U+2028, U+2029 and NEL are ordinary characters in the parser, the editor model and diffing.
- **Generated line breaks:** follow the document's first line break, or LF in a document without one.

**3. Documents are UTF-8.**

- A file that is not valid UTF-8 is not a document. It is not ingested, it stays untouched on disk (invariant 7), and it is reported with a stable error code.
- There is no automatic transcoding.

**4. Dialect v1.** It is defined by specifications, not by parser flags. comrak is the current adapter.

- **Generation set G.** This is what app commands, templates and edits produce.
  - Base: CommonMark 0.31.2, plus the GFM 0.29 extensions tables, task lists (`[ ]` / `[x]`), strikethrough and autolinks.
  - Footnotes `[^label]`.
  - Math: `$…$` and `$$…$$` (Pandoc `tex_math_dollars` rules), `` $`…`$ ``, and ```` ```math ````.
  - GitHub's five alerts (`> [!NOTE]`, `TIP`, `IMPORTANT`, `WARNING`, `CAUTION`).
  - YAML front matter opened by `---` on the first line.
  - Fenced code with an info string.
  - Links to other documents and files as relative paths.
- **Recognition set R.** This is what the renderer gives meaning to.
  - All of G and all of CommonMark core, including setext headings, indented code and reference links.
  - `\(…\)` and `\[…\]` (D21).
  - From raw HTML, only `<br>` and HTML comments. Comments are hidden in rendered views and revealed under the caret.
- **Everything else** is stored verbatim and shown as literal source text. That covers wikilinks, `==highlight==`, `%%comments%%`, block IDs, other alert types, other raw HTML and unknown extensions. None of it is hidden, executed or rewritten.

**5. App edits are minimal text edits.**

- Any command that changes syntax emits only the bytes it changes. Examples: the checkbox toggle, math delimiter conversion, a future link rewrite, a front-matter field edit.
- Such commands never re-serialize a document or its YAML through an AST printer.
- Every such command is idempotent: run twice, the second run emits no edits.

**6. Changing the dialect.** Adding syntax to G or R needs a new ADR and a new dialect version. The syntax must meet all five criteria in `docs/research/2026-11-19-competitor-survey.md` §1.2:

- documented by a specification or by at least two of GitHub, GitLab and Pandoc;
- does not change the meaning of existing CommonMark and stays visible where unsupported;
- readable without app-specific resolution rules;
- supported by the parser adapter and passing the conformance corpus;
- stores no machine state in the file.

**Exceptions accepted in v1:**

- `$` math, footnotes and front matter pass these criteria only partly (survey §1.2) and are admitted for their ubiquity.
- `\(…\)` recognition reinterprets CommonMark's escaped parenthesis. It is admitted by D21. Files converge on `$` through the conversion command.

**7. The dialect is independent of the ledger.** Ops store text. The dialect governs rendering and generation only. Op v1 carries no dialect version, and changing the dialect never changes the Op format.

## Consequences

- **Executable gates (Phase 3 for files, Phase 6a for rendering):**
  - **Conformance corpus:** the CommonMark 0.31.2 spec examples, the GFM 0.29 examples, and dialect cases (each row of survey §1.1, the plain-CommonMark degradation cases in `docs/research/2026-11-19-competitor-bench/`). It also includes the legacy cases RENDER-BLOCK-001, -INLINE-001, -WHITELIST-001, -RICH-001, -RICH-003, -RICH-004, -LINK-001 and -OUTLINE-001, rewritten.
  - **Byte round trip:** for arbitrary valid UTF-8 content (CRLF, lone CR, mixed endings, BOM, NFD, U+2028, no trailing newline), projecting and then re-ingesting returns the same bytes and generates zero Ops. A non-UTF-8 file is rejected with a stable code and left unchanged.
  - **Zero injection:** after any command, the bytes that differ from the previous text are exactly the edited range. Legacy STORE-006 and RENDER-RICH-003 become tests.
  - **Idempotence:** each syntax-changing command produces no edits on a second run.
- **External-edit ingestion** (architecture §6) must refine line-ending-only changes into CR insertions or deletions. It must not replace whole lines; otherwise a whole-file conversion would destroy per-character attribution. A plain line diff with small-hunk refinement does not do this by itself.
- **The editor's line model** must use CommonMark line breaks. For example, ropey's default `unicode_lines` feature counts U+2028 as a line break and has to be turned off or bypassed.
- **Live rendering** (ADR 0021) works inside R. Hiding or revealing syntax never changes bytes.
- **Resolved legacy contradictions:**
  - Export never filters or rewrites user content.
  - Raw HTML outside the allowlist is shown as text, not hidden.
  - No private URI schemes appear in files.
- **Follow-ups this does not decide:**
  - Attachments and images are not yet designed; whatever design follows must reference them by relative path.
  - Rewriting links on rename (survey R3) needs its own decision.
  - The repository macro file for math (survey R4) needs its own decision.
- **Comrak.** The adapter is pinned per release. comrak 0.59 has a reported source-position bug after leading reference definitions, recorded as fixed from 1.0.0-rc.1 (`docs/research/2026-11-19-stickymd-sharing.md`). Live rendering needs exact positions, so O5 should move to comrak 1.0 once it is stable.
- **On acceptance:** `docs/architecture.md` §2 gains an invariant: "Projected files contain only the document text, byte for byte; no machine state, no normalization." Its §6 and the roadmap Phase 3 and Phase 6a gates take the checks above.

## References

- docs/architecture.md (§2, §6)
- docs/adr/0017-signed-op-dag-ledger-with-published-crdts.md
- docs/adr/0021-live-render-editor-mode.md
- docs/research/2026-11-19-competitor-survey.md (§1)
- docs/research/2026-11-19-stickymd-sharing.md
- docs/research/2026-11-19-competitor-bench/
- docs/research/2026-11-18-decision-log.md (D21)
- docs/plan/10_rendering.md, docs/plan/03_storage/authority.md (§2.5), docs/acceptance-cases/03_rendering.md (legacy behaviour inventory)
- legacy/v0: docs/plan/00_engineering_constitution.md, docs/plan/02_positioning.md, docs/plan/17_tech_stack.md
