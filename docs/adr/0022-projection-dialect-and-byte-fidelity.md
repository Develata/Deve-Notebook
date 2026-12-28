# 0022. Projection dialect: standard Markdown, byte-faithful files

- Status: Accepted (D23, D24, D125, D132)
- Date: 2026-11-19
- Scope: decisions and testable properties. The counterexamples from review are required gate cases in Phases 3 and 6a.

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

- **Byte equality.** At the moment when a publish of `(DocId, Frontier F)` puts the file at its path, the file's bytes equal the document text at `F`, byte for byte. Any program may change it after that, and the document may have gone on since the publish began (D125).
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
- **Line breaks.** A line break is LF, CR or CRLF (CommonMark 0.31.2 §2.1). This holds in the parser, the editor model, diffing and every text command. U+2028, U+2029 and NEL are ordinary characters. With ropey this means the `cr_lines` feature without `unicode_lines`.
- **NUL.** CommonMark replaces U+0000 with U+FFFD for parsing (§2.3). That replacement exists only in derived views and maps back to the original range. The source view shows control characters distinguishably.
- **External edits.** An external edit that changes only line endings is a real edit.
  - Ingestion aligns the new bytes against the text at `F_B`.
  - It expresses the change as the minimal insertions and deletions of CR and LF characters. A run of blank lines may be replaced whole if more than 10,000 of its breaks change and neither run lies in the other (D125).
  - Every unchanged character keeps its identity, including surviving CR and LF characters.
  - An alignment is ambiguous if a concurrent change touches the range over which a hunk can slide (for example, among duplicate lines). The change then becomes a candidate branch (architecture §6). Otherwise the leftmost alignment is taken (D125).
- **`F_B`, for every external edit** (D125): the frontier of the version of which the host takes the saved text for an edit. It is the last version that the file held, or an earlier one if the text fits that better (`docs/work/3-intake.md`). The parent of a candidate branch is always the last one.
- **The size of an external edit.** One save may need at most 100,000 ops (D125). For a save changing only line endings, the [searches over runs of CR and LF](../work/3-intake.md#which-diff) may also account for at most 100,000 insertions and deletions in total (D132). A run needing no search counts as zero and a search that gives up counts as 10,000. Exceeding either limit enters no part of the save. Only this document's projection pauses, the file stays as saved and its bytes remain retrievable.
- **Generated line breaks.**
  - **Caret positions.** The position between the CR and the LF of a CRLF is not a caret position; a caret there snaps to before the CR.
  - **Line-break insertion.** This primitive (a plain Enter) adds exactly one logical line break at any position, including one between a CR and an LF.
    - It inserts the first of these that adds exactly one logical line break: the preferred separator, then CRLF, then LF.
    - The preferred separator is the first line break in the command's edit base, or LF if it has none.
    - Example: a preferred CR typed just before an existing LF would merge with it, so CRLF is inserted instead.
  - **Editor Enter.** With an empty caret, Enter calls the primitive at the caret, which is never inside a CRLF. With a non-empty selection, Enter deletes the selection and calls the primitive at the deletion point, without snapping. The preferred separator is still read from the edit base. Example: in `\rX\n` with `X` selected, the result is `\r\r\n`.
  - **Final caret.** The inserted characters always fall inside a single logical line break. The caret ends right after that break, which is never inside a CRLF. In the example above the caret ends at offset 3.
  - **Structural Enter.** Enter can also run a structural command, such as continuing a list or leaving an empty list item (legacy RENDER-RICH-003). Each is a separate command with its own expected bytes, not this primitive.
  - Pasted and external input keep their own bytes.

### 3. Which files are documents

- **Candidates.** A document candidate is a regular file whose extension is `.md` (ASCII case-insensitive) and that is not ignored. Ignore rules are fixed in Phase 3. Other files are not documents; attachments need a separate decision.
- **Losing candidacy.** A tracked file can stop being a candidate: it is renamed to another extension, or an ignore rule starts covering it.
  - Phase 3 must define what then happens to its DocId, its path binding and its pending publish.
  - Its gate renames `a.md` to `a.txt` and then creates a new `a.md`. It asserts the expected binding of both files, not only that neither is bound to the wrong document.
- **Encoding.** A candidate must be valid UTF-8 in its entirety.
  - There is no transcoding.
  - The check cannot infer the encoding a file was authored in. For example, UTF-16LE without a BOM can decode as valid UTF-8 containing NULs, and is then accepted as text.
- **Failure path.**
  - **New non-UTF-8 file.** It is not ingested, it stays untouched, and it is reported with a stable error code.
  - **Tracked file that becomes non-UTF-8.** The bytes may be read at the file's path, or found in the backup path after an atomic publish swapped them out (architecture §6). The ADR fixes properties; Phase 3 designs the mechanism.
    - **Retrievable.** Every version of the file's bytes that the host observes stays retrievable until it is explicitly discarded, including versions written later through an old file descriptor. A version is observed when the transaction that keeps it has returned. Files over 16 MiB are not kept, and nothing is written over them (D125).
    - **No Op from invalid bytes.** No text Op is created from non-UTF-8 bytes. The document keeps its DocId. Its projection pauses with a locatable stable error, and other documents are unaffected.
    - **Resume (D23).**
      - Bytes read at the file's path: the document resumes when that file is valid UTF-8 again, and at most 16 MiB (D125). The valid content `V` is ingested exactly once as an external edit against `F_B` (§2).
      - Bytes found in the backup path: only an explicit recovery resumes.
    - The host's own output is never ingested as an external edit.
    - **Constraints on Phase 3.** Architecture §6's check of the file's path is unchanged. Recovery alone never advances a publish record.
    - **Recovery cases** ([publication](../work/3-publish.md) and [intake](../work/3-intake.md)):
      - **States of the file's path at recovery.** It may hold the version this swap wrote (`N`), the last published version (`B`), a new valid `V`, invalid bytes, or nothing; a later pending version `N₂` may already be queued.
      - **Windows (6b, D125).** `ReplaceFileW` error 1177.
      - **Before the first publish.** The path may already be occupied before the document's first successful publish, so there is no last written Frontier. Phase 3 defines the base and the binding, and no `edit_base` may be fabricated.
      - **No publish pending.** A tracked file that turns non-UTF-8 while no publish is pending.
      - **Durability.** The point at which a pause is durable, and what may not advance before it.
      - **Restarts.** The restart points of the design.

### 4. Dialect v1

The dialect is defined by specifications, not by parser flags; comrak is the current adapter. Its base is CommonMark 0.31.2 plus these named GFM extensions: tables, task list items, strikethrough and extended autolinks. The base is not GFM 0.29 as a whole spec, because 0.31.2 changed rules such as HTML comments and 0.31.2 governs.

**Generation set G.** These are the only forms that app commands, templates and edits emit:

- CommonMark block and inline constructs, except raw HTML.
- GFM tables and strikethrough `~~`.
- Task items `- [ ] ` and `- [x] ` (lowercase `x`).
- Footnote references `[^label]` with their definitions.
- Math: `$…$` inline and `$$…$$` display (D21). Display math the app generates new puts each `$$` on its own line. Delimiter conversion keeps a formula where it is (§6, D23).
- The five GitHub alerts as a top-level blockquote.
- YAML front matter, following the rules below.
- Fenced code whose info string does not start with the word `math`.
- Links and images by relative path or `http(s)` URL.

**Recognition set R.** This is what the renderer gives meaning to:

- **CommonMark.** All CommonMark 0.31.2 syntax at the parse level.
- **GFM.** The GFM extensions above. Task markers `[x]` and `[X]` count only when followed by whitespace.
- **Footnotes.**
  - A footnote reference with no definition stays literal text.
  - When a label has several definitions, the first one wins, as with link reference definitions (CommonMark §4.7). Later duplicates are shown as literal source (D23).
- **Math:**
  - **`$…$` and `$$…$$`.** The rules come from Pandoc's `tex_math_dollars`. For `$…$`:
    - an opening `$` must be followed immediately by a non-whitespace character;
    - a closing `$` must be preceded immediately by a non-whitespace character, and must not be followed immediately by an ASCII digit;
    - whitespace means Unicode `White_Space`, so U+00A0 and the ideographic space U+3000 count (D23).
    - The product adapter enforces this. comrak 0.59 tests ASCII bytes only, so the adapter corrects it. The rule is stricter than Pandoc 3.13 at the closing `$`.
  - **Lone `=` lines (D24).** CommonMark block structure comes first. Consider a display formula written as five lines: `$$`, `1`, `=`, `2`, `$$`.
    - The `=` line is a setext underline, as in comrak 0.59 and 1.0.0-rc.1, so the lines read as an H1 (`$$`, `1`) and a paragraph (`2`, `$$`).
    - Pandoc 3.13 reads display math instead.
    - The conversion's equals-line join (§6) is the remedy: it repairs the source, and the adapter does not change the block structure.
  - **Code forms.** `` $`…`$ ``, and a `math` fence (see Fenced code).
  - **LaTeX forms.** `\(…\)` and `\[…\]` (D21).
- **Fenced code.** The first word of the info string decides, matched exactly and case-sensitively:
  - `math` is display math;
  - `mermaid` gets a diagram preview (ADR 0021);
  - anything else is code.
- **Alerts.** The five types, case-insensitive, recognized only in a top-level blockquote whose first line is the marker. GitHub does not nest alerts. Other types, and nested alerts, render as plain blockquotes.
- **Front matter.**
  - Opening: an optional BOM, then a first line exactly `---`.
  - Closing: the earliest following line that is exactly `---` or `...`. Lines may end in LF, CR or CRLF, and the block may be empty.
  - Unclosed: only the front-matter candidate is withdrawn. The document is parsed under the rest of the product dialect, where a first `---` line is a thematic break.
  - Invalid YAML: shown as source.
  - Field edits on ambiguous front matter emit no edits.
  - Live rendering needs exact source positions. Use comrak 1.4.0 subject to the conformance counts above (D127). Version 0.59 shifts positions after a leading reference definition.
- Architecture invariant 10 covers byte equality at publication (D129). Architecture §6 covers ingestion and recovery.

## References

- docs/architecture.md (§2, §4, §6)
- docs/adr/0017-signed-op-dag-ledger-with-published-crdts.md
- docs/adr/0021-live-render-editor-mode.md
- docs/research/2026-11-19-competitor-survey.md (§1)
- docs/research/2026-11-19-stickymd-sharing.md
- docs/research/2026-11-19-competitor-bench/
- docs/research/2026-11-18-decision-log.md (D21, D23, D125)
- docs/plan/10_rendering.md, docs/plan/03_storage/authority.md (§2.5), docs/acceptance-cases/03_rendering.md, docs/acceptance-cases/12_tech_release.md (legacy behaviour inventory)
- legacy/v0: docs/plan/00_engineering_constitution.md, docs/plan/02_positioning.md, docs/plan/17_tech_stack.md
- StickyMD: docs/plan/07_editor_and_ime.md ("AI 数学分隔符语义转换"), crates/stickymd-app/src/flow/editor.rs (rejection samples)
- https://spec.commonmark.org/0.31.2/ , https://github.github.com/gfm/ , https://pandoc.org/MANUAL.html#extension-tex_math_dollars
