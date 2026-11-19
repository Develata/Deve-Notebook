# 0022. Projection dialect: standard Markdown, byte-faithful files

- Status: Proposed
- Date: 2026-11-19
- Revision: r3. r1 was revised after a GPT-6.2 adversarial review (19 findings). r2 was revised after a GPT-6.2 delta review (12 new findings, verdict BLOCK). Both reviews are preserved in `docs/research/2026-11-19-adr0022-codex-review.md` and `docs/research/2026-11-19-adr0022-codex-delta-review.md`. The owner confirmed r3's product rules as decision D23: remote fetch, `mailto`, mid-line display conversion, `$` whitespace, duplicate footnotes, non-activatable targets and non-UTF-8 recovery.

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
  - It expresses the change as the minimal insertions and deletions of CR and LF characters.
  - Every unchanged character keeps its identity, including surviving CR and LF characters.
  - If alignment is ambiguous (for example, duplicate lines), the change becomes a candidate branch (architecture §6).
- **Generated line breaks.**
  - **Caret positions.** The position between the CR and the LF of a CRLF is not a caret position; a caret there snaps to before the CR.
  - **Line-break insertion.** This primitive (a plain Enter) adds exactly one logical line break at any position, including one between a CR and an LF.
    - It inserts the first of these that adds exactly one logical line break: the document's preferred separator (its first line break, or LF if it has none), then CRLF, then LF.
    - Example: a preferred CR typed just before an existing LF would merge with it, so CRLF is inserted instead.
  - **Selections.** With a non-empty selection, Enter deletes the selection and then applies the primitive at the deletion point.
  - **Structural Enter.** Enter can also run a structural command, such as continuing a list or leaving an empty list item (legacy RENDER-RICH-003). Each is a separate command with its own expected bytes, not this primitive.
  - The rule reads the command's edit base. Pasted and external input keep their own bytes.

### 3. Which files are documents

- **Candidates.** A document candidate is a regular file whose extension is `.md` (ASCII case-insensitive) and that is not ignored. Ignore rules are fixed in Phase 3. Other files are not documents; attachments need a separate decision.
- **Losing candidacy.** A tracked file can stop being a candidate: it is renamed to another extension, or an ignore rule starts covering it. Phase 3 must define what then happens to its DocId, its path binding and its pending publish. Its gate renames `a.md` to `a.txt`, creates a new `a.md`, and asserts that neither file is silently bound to the wrong document.
- **Encoding.** A candidate must be valid UTF-8 in its entirety.
  - There is no transcoding.
  - The check cannot infer the encoding a file was authored in. For example, UTF-16LE without a BOM can decode as valid UTF-8 containing NULs, and is then accepted as text.
- **Failure path.**
  - **New non-UTF-8 file.** It is not ingested, it stays untouched, and it is reported with a stable error code.
  - **Tracked file that becomes non-UTF-8.** The non-UTF-8 bytes may be at the file's path, or in the backup path when they were swapped out during an atomic publish (architecture §6).
    - **Pause record.** A persistent record names the path that holds the non-UTF-8 bytes, their hash, the file's `F_B` and its pending version. Those bytes are never overwritten or deleted while the record exists.
    - **While paused.** No text Op is created from those bytes. The document keeps its DocId and its pending version. Its projection pauses with a locatable stable error, and other documents are unaffected.
    - **Resume, bytes at the file's path.** When that file becomes valid UTF-8 `V`, `V` is ingested exactly once as an external edit against `F_B`.
    - **Resume, bytes in the backup path.** Only an explicit recovery resumes. It keeps the bytes as a retrievable recovery file. The file's path then goes through architecture §6's restart check: if it equals the pending version, only the record advances; anything else is an external edit.
    - The host's own output is never ingested as an external edit.

### 4. Dialect v1

The dialect is defined by specifications, not by parser flags; comrak is the current adapter. Its base is CommonMark 0.31.2 plus these named GFM extensions: tables, task list items, strikethrough and extended autolinks. The base is not GFM 0.29 as a whole spec, because 0.31.2 changed rules such as HTML comments and 0.31.2 governs.

**Generation set G.** These are the only forms that app commands, templates and edits emit:

- CommonMark block and inline constructs, except raw HTML.
- GFM tables and strikethrough `~~`.
- Task items `- [ ] ` and `- [x] ` (lowercase `x`).
- Footnote references `[^label]` with their definitions.
- Math: `$…$` inline and `$$…$$` display (D21). Display math the app generates new puts each `$$` on its own line. Delimiter conversion keeps a formula where it is (§6).
- The five GitHub alerts as a top-level blockquote.
- YAML front matter, following the rules below.
- Fenced code whose info string does not start with the word `math`.
- Links and images by relative path or `http(s)` URL.

**Recognition set R.** This is what the renderer gives meaning to:

- **CommonMark.** All CommonMark 0.31.2 syntax at the parse level.
- **GFM.** The GFM extensions above. Task markers `[x]` and `[X]` count only when followed by whitespace.
- **Footnotes.**
  - A footnote reference with no definition stays literal text.
  - When a label has several definitions, the first one wins, as with link reference definitions (CommonMark §4.7). Later duplicates are shown as literal source.
- **Math:**
  - **`$…$` and `$$…$$`.** The rules come from Pandoc's `tex_math_dollars`. For `$…$`:
    - an opening `$` must be followed immediately by a non-whitespace character;
    - a closing `$` must be preceded immediately by a non-whitespace character, and must not be followed immediately by an ASCII digit;
    - whitespace means Unicode `White_Space`, so U+00A0 and the ideographic space U+3000 count.
    - This is stricter than Pandoc 3.13 at the closing `$`. Where the adapter differs, the adapter is corrected or the case is listed. For example, comrak 0.59 tests ASCII bytes only.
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
  - Unclosed: there is no front matter, and the whole document is parsed as ordinary CommonMark. A first `---` line is then a thematic break.
  - Invalid YAML: shown as source.
  - Field edits on ambiguous front matter emit no edits.
  - comrak 0.59's `split_off_front_matter` prefers a later CRLF closing line and does not accept CR, so the adapter recognizes front matter itself.
- **Raw HTML.**
  - Only two forms take effect: `<br>` and closed HTML comments. `<br>` is case-insensitive, in the forms `<br>`, `<br/>` or `<br />`, with no attributes.
  - A closed comment hides exactly its `<!--`…`-->` span in live and preview views. Other text in the same raw HTML block is shown as literal source.
  - An unclosed comment, and all other HTML, is shown as literal source.

**Everything else** is stored verbatim and shown as literal text. That covers wikilinks, `==highlight==`, `%%comments%%`, block IDs, unknown extensions and the like. Standard CommonMark interpretation still applies inside it: for example, `[[Note]]` next to a `[Note]: x` definition contains a link, as in any CommonMark renderer.

**Conformance has three layers.**

- **Base configuration.** With no extensions, every CommonMark 0.31.2 example must match the specification's HTML.
- **Product configuration.** The product configuration must match the named GFM extension examples. It must also match a listed override for each base example whose result the extensions or the front-matter rule change. With comrak 0.59 the list has 7 of the 652 examples:
  - 12: the escapes `\[\\\]` read as display math;
  - 602, 608, 611 and 612: extended autolinks;
  - 96 and 98: front matter at the start of the document.
  - The list is regenerated whenever the adapter changes.
- **Safe view.** The product's safe view is a third layer. Each place where it deviates from the HTML output is listed case by case; for example, raw HTML is shown as text.

### 5. Visibility and activation

- **Review sees hidden content.** Review, history and diff views show the source of every changed range, including content that the rendered view hides or drops: closed comments, table cells beyond the header width, and collapsed content.
- **Reveal in live views.** Live views offer a keyboard-accessible reveal of the source, including in read-only views. Revealing never grants write access.
- **One activation policy.** It covers Markdown links, autolinks, images, and math `\href` / `\url`:
  - **What activates.** `http`, `https` and `mailto` targets and relative paths activate, and only on an explicit gesture. Legacy RENDER-LINK-001 covers `http(s)`; `mailto` is added because it only hands an address to the mail client.
  - **Network-path references.** A reference of the form `//host/…` is remote, not a relative path. The app has no base scheme to resolve it, so it is shown but cannot be activated.
  - **Relative paths.** Until the link-identity decision (survey R3), a relative path resolves against the current file tree at activation time, as in other Markdown tools. A fragment-only reference (`#…`) stays in the current document. A relative path that resolves outside the repository is shown but cannot be activated.
  - Any other target is shown but cannot be activated.
- **No automatic remote fetch.**
  - Remote resources are never fetched automatically. Otherwise any writer could make every viewer's client send requests that carry data out, through tracking images or URLs built from document text. Writers include agents, peers and external tools.
  - A remote image shows its alt text and URL with an explicit load action.
  - Mermaid diagrams load nothing remote.
  - This rule was added in r2. It changes legacy behaviour: the legacy image widget loaded `src` on render.
- **Failing widgets.** A recognized construct that fails to render, such as malformed math or a broken diagram, shows its source with an error mark. It creates no text Op, and other blocks render normally.

### 6. App edits are minimal, target-state intents

- **Edit shape.** A command that changes syntax is a target-state intent against a base Frontier. Examples: `set_checked(true)`, delimiter conversion, a front-matter field edit.
  - Its allowed edit ranges are determined from the intent before it runs.
  - It never re-serializes a document or its YAML through an AST printer.
- **Idempotence.**
  - A retried request lands once (A1).
  - Re-issuing the same target-state intent on the resulting text emits no edits.
  - A toggle is two different intents, not one idempotent command.
- **Concurrency.**
  - Signed Ops from different peers that change the same marker merge under the CRDT and are flagged as an overlap for review (D3). One such outcome is `[xx]`. The dialect does not repair it.
  - An agent command against a stale base that overlaps other edits is not applied. The agent gets the new base and redoes it (architecture §6).
- **Delimiter conversion.** It runs two steps, in the order set by the port contract (`docs/research/2026-11-19-stickymd-sharing.md`, from StickyMD's conversion contract).
  - **Step 1, equals-line join.**
    - It removes only the line break and whitespace on each side of a lone `=` line inside a formula range. Otherwise comrak reads such a line as a setext underline before math is parsed (kivikakk/comrak#880).
    - A formula is skipped if it contains an unescaped `%`, an explicit line break (`\\`, `\cr`, `\newline` and the like), a backslash followed by whitespace, or `\begin` / `\end` (the port contract's exclusions). In a formula without these, the removed characters are whitespace that TeX ignores in math mode, so the rendered formula is unchanged. A `%` comment is the reason for the exclusion: joining `a % note`, `=`, `b` would move `=b` into the comment.
    - Before the join there is no math node to compare, so this step is checked by its own invariant (only those characters are removed), not by the re-parse check.
  - **Step 2, delimiter replacement.**
    - It replaces only delimiter bytes, and the formula's inner bytes stay as they are. The original delimiter is read from the source bytes, because comrak's math node does not record it.
    - A `\(…\)` or `\[…\]` formula is converted whenever the result re-parses, in its original context, as math of the same kind with identical content. Every other formula is left unchanged and reported. Examples:
      - `\(x\)2` is skipped, because a closing `$` followed by a digit is not math;
      - `\( x \)` is skipped, because of the inner spaces.
    - A mid-line `\[x\]` becomes `$$x$$` in place, which comrak also reads as display math. G's own-line rule applies only to display math the app generates new.
  - **Whole-command check.** Running the command again on its own result must emit no edits. Otherwise the whole command is rejected and changes nothing (StickyMD's rule).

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
  - `\(…\)` recognition reinterprets CommonMark's escaped parenthesis. D21 admits it, and convertible formulas converge on `$` through the conversion command.
- **History and rollback.** History is rendered with the current dialect. Ops are text, so rolling the dialect back is a software rollback, not a data migration.

### 8. The dialect is independent of the ledger

Ops store text. The dialect governs rendering and generation only. Op v1 carries no dialect version, and changing the dialect never changes the Op format.

## Consequences

**Gates.** Each one is an asserting test that fails with a non-zero exit. The cases in `docs/research/2026-11-19-competitor-bench/` are seed inputs, not gates. Syntax-aware commands compute their edits in `deve-render` with comrak, so their gates belong to Phase 6a.

- **Parse conformance (Phase 6a).**
  - Base configuration: every CommonMark 0.31.2 example matches the specification's HTML.
  - Product configuration: the named GFM extension examples, plus the listed overrides. With comrak 0.59 the overrides are examples 12, 96, 98, 602, 608, 611 and 612.
  - `$` boundaries: U+00A0 and U+3000 after an opening `$` or before a closing `$`; a closing `$` followed by a digit; a lone `=` line inside display math.
  - The view layer's deviations, listed case by case.
- **View cases (Phase 6a).**
  - Each row of survey §1.1.
  - The legacy cases RENDER-BLOCK-001, -INLINE-001, -WHITELIST-001, -RICH-001, -RICH-003, -RICH-004, -LINK-001, -MERMAID-001 and -OUTLINE-001, rewritten.
  - Nested and unknown alerts; `[X]`; a footnote reference with a missing definition; duplicate footnote definitions; a wikilink beside a reference definition.
  - Comments: an unclosed comment; a closed comment followed by text on the same line, where the text stays visible.
  - Front matter: unclosed front matter followed by a heading.
  - Fences: a `math` fence rendered as math; no command or template emits a `math` fence.
  - Hidden content: an overflow table cell visible in diff, including on the deleted side; the keyboard reveal in a read-only view; NUL distinguishable from a real U+FFFD at the same source offset.
  - Failing widgets: a failing diagram and malformed math showing their source.
  - Activation: `javascript:` links and `//host` references are not activatable, including through `\href`.
- **No automatic remote requests (Phase 6a; also Phase 5 before a read-only web view is exposed, if one is adopted).**
  - Opening, scrolling, hovering, moving the caret into a Mermaid block, and server-side rendering issue zero requests triggered by document content.
  - A remote image shows alt text and URL until its load action.
  - A local Mermaid diagram still previews.
- **File bytes (Phase 3).** Each check reads the real on-disk bytes.
  - **Arbitrary valid UTF-8.** Covers CR, CRLF, mixed endings, BOM, NFD, NUL, U+2028, U+2029, NEL, tabs, and no trailing newline. After publish, a forced rescan and a host restart: the bytes are equal, zero new Ops are counted from the publish, and the Frontier is unchanged.
  - **Non-UTF-8, the cases.** A new file. A tracked file that turns non-UTF-8 at first scan, at the file's path, in the backup path after a crash following the swap, and through a write to an old file descriptor.
  - **Non-UTF-8, while paused.** The original bytes are retrievable, and zero new Ops are counted from the pause.
  - **Non-UTF-8, after resume.** A valid `V` is ingested exactly once, and the pending record and the Frontier are correct. A host restart is tested both before and after recovery.
- **Line-ending ingestion (Phase 3).**
  - Conversions between LF, CR and CRLF in every direction, mixed endings, and a trailing newline added or removed.
  - The Ops are exactly the minimal CR or LF insertions and deletions. For example, `a\r\nb` → `a\rb` deletes only the LF, and the surviving CR keeps its identity.
  - Every unchanged character keeps its `(ID, value, author)`, including surviving CR and LF characters.
  - Ambiguous alignment produces a candidate branch.
- **Enter rule (Phase 6a).**
  - The input space: every string of length up to 5 over {`a`, CR, LF}, and every insertion position, including the 142 positions inside a CRLF. That is 2,005 cases.
  - In every case, a line-break insertion adds exactly one logical line break.
  - Enter with a non-empty selection, and list continuation and exit (RENDER-RICH-003), are tested separately with exact bytes.
- **Edits (Phase 6a).**
  - For each syntax-changing command:
    - **Exact output.** Assert the exact replaced bytes in each allowed range, the actual Ops, and the published file. Every other character keeps its `(ID, value, author)`.
    - **Clients.** Tested with emoji and with a UTF-16 client.
    - **Retries.** A retried request lands once.
    - **Same intent twice.** A repeated target-state intent emits no edits; two real clicks are two intents.
  - **Concurrency.** Signed `set_checked` Ops from two offline peers merge and are flagged as an overlap. A stale agent `set_checked` that overlaps gets the new base and creates zero new Ops.
  - **Delimiter conversion.**
    - Converts `\(x\)`, a `\[x\]` on its own lines, a mid-line `\[x\]`, and a `\[…\]` containing a lone `=` line.
    - Skips and reports `\(x\)2`, `\( x \)`, and a `\[…\]` with a lone `=` line and a `%` comment.
    - Checks the output bytes, the formula ranges, the inner characters' authors and the surrounding text.
    - A second run emits no edits.

Other consequences:

- **Editor line model.** It uses CommonMark line breaks.
- **Live rendering.** ADR 0021 works inside R, and hiding or revealing syntax never changes bytes.
- **Resolved legacy contradictions:**
  - Markdown source export never filters or rewrites user content.
  - Raw HTML outside the allowlist is shown as text.
  - The app never generates private schemes.
- **Follow-ups this ADR does not decide:**
  - Attachments: repository attachments are referenced by relative path; their storage and naming need a separate decision.
  - Link-to-ID binding and rewriting links on rename (survey R3). That decision must define:
    - what happens when a target is renamed and its old path is reused;
    - what happens when a bound target disappears, or a target is ambiguous;
    - what happens when two devices disambiguate case collisions differently;
    - what a relative-link activation opens once identity binding exists.
  - Losing candidacy for a tracked file (Phase 3, §3).
  - The repository macro file for math (survey R4).
  - The exact ignore syntax (Phase 3).
- **comrak.**
  - The adapter is pinned per release, and the conformance override list is regenerated with it.
  - comrak 0.59 shifts source positions after a leading reference definition; 1.0.0-rc.1 fixes it (`docs/research/2026-11-19-stickymd-sharing.md`). Live rendering needs exact positions, so O5 should move to comrak 1.0 once it is stable.
- **On acceptance.**
  - `docs/architecture.md` §2 gains an invariant: "After each successful publish, a projected file contains only the document text at that Frontier, byte for byte; no machine state, no normalization."
  - Its §6 takes the non-UTF-8 failure branch and the line-ending ingestion rule.
  - The roadmap's Phase 3 and 6a gates take the checks above, and Phase 5 takes the remote-request gate if the read-only web view is adopted.

## References

- docs/architecture.md (§2, §4, §6)
- docs/adr/0017-signed-op-dag-ledger-with-published-crdts.md
- docs/adr/0021-live-render-editor-mode.md
- docs/research/2026-11-19-competitor-survey.md (§1)
- docs/research/2026-11-19-stickymd-sharing.md
- docs/research/2026-11-19-competitor-bench/
- docs/research/2026-11-19-adr0022-codex-review.md
- docs/research/2026-11-19-adr0022-codex-delta-review.md
- docs/research/2026-11-18-decision-log.md (D21)
- docs/plan/10_rendering.md, docs/plan/03_storage/authority.md (§2.5), docs/acceptance-cases/03_rendering.md, docs/acceptance-cases/12_tech_release.md (legacy behaviour inventory)
- legacy/v0: docs/plan/00_engineering_constitution.md, docs/plan/02_positioning.md, docs/plan/17_tech_stack.md
- https://spec.commonmark.org/0.31.2/ , https://github.github.com/gfm/ , https://pandoc.org/MANUAL.html#extension-tex_math_dollars
