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
  - comrak 0.59's `split_off_front_matter` prefers a later CRLF closing line and does not accept CR, so the adapter recognizes front matter itself.
- **Raw HTML.**
  - Only two forms take effect: `<br>` and HTML comments. `<br>` is case-insensitive, in the forms `<br>`, `<br/>` or `<br />`, with no attributes.
  - An HTML comment is what CommonMark 0.31.2 defines as one, including `<!-->` and `<!--->`. A comment hides exactly its own span in live and preview views. Other text in the same raw HTML block is shown as literal source.
  - An unclosed comment, and all other HTML, is shown as literal source.

**Everything else** is stored verbatim and shown as literal text. That covers wikilinks, `==highlight==`, `%%comments%%`, block IDs, unknown extensions and the like. Standard CommonMark interpretation still applies inside it: for example, `[[Note]]` next to a `[Note]: x` definition contains a link, as in any CommonMark renderer.

**Conformance has three layers.**

- **Base configuration.** With no extensions, every CommonMark 0.31.2 example must match the specification's HTML. The comparison enables raw HTML output (`render.unsafe` in comrak), only to match the specification; the safe view is checked separately. comrak 0.59 matches all 652 examples this way.
- **Product configuration.** It runs all 652 examples too. Each override must follow from a rule of the dialect, not from an adapter's output.
  - **646 keep the official HTML.**
  - **6 have fixed, reviewed expectations.** The fixture records the complete expected HTML or structure of each.
    - 12: by D21, `\[\\\]` is display math containing `\\`.
    - 608, 611 and 612: GFM extended autolinks. The linked targets are `https://foo.bar`, `https://example.com` and `mailto:foo@bar.example.com`, and the surrounding text is unchanged.
    - 96: front matter `Foo`, then an H2 `Bar` and a paragraph `Baz`.
    - 98: empty front matter and an empty body.
  - **Example 602 keeps the official HTML.** GFM starts an extended autolink only at the start of a line, after whitespace, or after `*`, `_`, `~` or `(`. comrak 0.59 and 1.0.0-rc.1 link it anyway, so the adapter corrects it. A second implementation agrees with this list: Pandoc 3.13's `commonmark` and `gfm` readers differ on 608, 611 and 612, and not on 602.
  - **Changing the list.** Regenerating the differences after an adapter change only proposes changes. Changing the list or its expectations is a §7 change.
  - **GFM examples.** The named GFM extension examples run separately.
- **Safe view.** The product's safe view is a third layer. Each place where it deviates from the HTML output is listed case by case; for example, raw HTML is shown as text.

### 5. Visibility and activation

- **Review sees hidden content.** Review, history and diff views show the source of every changed range, including content that the rendered view hides or drops: comments, table cells beyond the header width, and collapsed content.
- **Reveal in live views.** Live views offer a keyboard-accessible reveal of the source, including in read-only views. Revealing never grants write access.
- **One activation policy.** It covers Markdown links, autolinks, images, and math `\href` / `\url`:
  - **Schemes.** `http` and `https` targets activate only on an explicit gesture (legacy RENDER-LINK-001). A `mailto` URI is handed to the mail handler, also only on an explicit gesture (D23).
  - **Relative paths.**
    - A relative path resolves against the directory of the document that contains it, at activation time, as in other Markdown tools. Binding links to target identity is the survey R3 decision.
    - A fragment-only reference (`#…`) stays in the current document.
    - The resolved target is checked after symbolic links are followed. A target outside the repository is shown but cannot be activated (D23).
    - The check applies to the object actually opened. If the target changes between the check and the open, activation fails safely.
  - **Network-path references.** A reference of the form `//host/…` is remote, not a relative path. The app has no base scheme to resolve it, so it is shown but cannot be activated (D23). For an image this is read as having no load action either.
  - Any other target is shown but cannot be activated.
- **No automatic remote fetch (D23).**
  - Remote resources are never fetched automatically. Otherwise any writer could make every viewer's client send requests that carry data out, through tracking images or URLs built from document text. Writers include agents, peers and external tools.
  - A URL that needs a gesture is not requested before the gesture, by the client or by the server, whatever its host. That includes the deployment's own host. Relative repository attachments load after the repository-boundary and permission checks.
  - A remote `http(s)` image shows its alt text and URL with an explicit load action.
  - Mermaid diagrams load nothing remote.
  - This rule changes legacy behaviour: the legacy image widget loaded `src` on render.
- **Failing widgets.** A recognized construct that fails to render, such as a broken diagram, shows its source with an error mark. Math renders what it can, and shows unknown commands and unreadable parts as red source, with an error mark (D84, ADR 0021); math of which nothing renders shows its source. It creates no text Op, and other blocks render normally.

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
- **Delimiter conversion.** It runs two steps, in the order set by the port contract (`docs/research/2026-11-19-stickymd-sharing.md`, from StickyMD's conversion contract): an equals-line join, then delimiter replacement. Its properties:
  - **All or nothing per formula.** A formula is either converted completely or left byte-identical and reported. Example: in `\(a`, `=`, `b\)2` the join alone would succeed, but `$a=b$2` is not math, so the formula keeps its original bytes.
  - **Join bound.**
    - The join removes only the line break and whitespace at the seams on each side of a lone `=` line.
    - It does so only where it can establish that the formula's meaning is unchanged. Otherwise that join is not applied. Example: inside `\text{a`, `=`, `b}` the line breaks are significant.
  - **Precedence.**
    - Whole-command rejection (below) overrides everything.
    - Otherwise, the candidates are the formulas comrak recognizes after the safe joins.
    - Each candidate is converted whenever its delimiter replacement passes the re-parse check. Every other candidate is left byte-identical and reported.
    - Example: an indented `\[\text{a`, `    =`, `b}\]` is recognized without a join; its join is unsafe, so only its delimiters change.
  - **Delimiter bytes only.**
    - Replacement changes only delimiter bytes, and the original delimiter is read from the source bytes. comrak's math node does not record it.
    - A `\(…\)` or `\[…\]` formula is converted whenever the result re-parses, in its original context, as math of the same kind with identical content.
    - Skipped examples: `\(x\)2`, because a closing `# 0022. Projection dialect: standard Markdown, byte-faithful files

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
 followed by a digit is not math; and `\( x \)`, because of the inner spaces.
    - A mid-line `\[x\]` becomes `$x$` in place (D23); comrak 0.59 and Pandoc 3.13 both read that as display math.
  - **Line breaks.** Both steps use §2's line breaks: LF, CR and CRLF.
  - **Scope.** Only formulas wholly inside the selection are processed, or the whole document when there is no selection.
  - **Whole command.** Before committing, the command runs both steps again on the mapped scope, without side effects. If that run would change the text, the whole command is rejected: no Op, no Frontier change and no undo entry.
  - **Phase 6a must define** the join's rules when porting: which formula contexts allow it. The port contract's exclusions are a starting point, not a proof: an unescaped `%`, explicit line breaks, a backslash followed by whitespace, and `\begin` / `\end`.

### 7. Changing the dialect

- **What needs a new ADR and dialect version.** Any change to G or R, to parse precedence, to the conformance overrides, or to visibility or activation semantics.
- **New syntax.** It must meet all five criteria in survey §1.2:
  - it is documented by a specification, or by at least two of GitHub, GitLab and Pandoc;
  - it does not change the meaning of existing CommonMark, and stays visible where unsupported;
  - it is readable without app-specific resolution rules;
  - the adapter supports it and it passes the conformance corpus;
  - it stores no machine state in the file.
- **Exceptions accepted in v1:**
  - `# 0022. Projection dialect: standard Markdown, byte-faithful files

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
 math, footnotes and front matter pass these criteria only in part (survey §1.2). They are admitted for their ubiquity.
  - `\(…\)` recognition reinterprets CommonMark's escaped parenthesis. D21 admits it, and convertible formulas converge on `# 0022. Projection dialect: standard Markdown, byte-faithful files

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
 through the conversion command.
- **History and rollback.** History is rendered with the current dialect. Ops are text, so rolling the dialect back is a software rollback, not a data migration.

### 8. The dialect is independent of the ledger

Ops store text. The dialect governs rendering and generation only. Op v1 carries no dialect version, and changing the dialect never changes the Op format.

## Consequences

**Gates.** Each one is an asserting test that fails with a non-zero exit. The cases in `docs/research/2026-11-19-competitor-bench/` are seed inputs, not gates. Syntax-aware commands compute their edits in `deve-render` with comrak, so their gates belong to Phase 6a.

- **Parse conformance (Phase 6a).**
  - Base configuration: all 652 CommonMark 0.31.2 examples match the specification's HTML.
  - Product configuration: all 652 examples, 646 against the official HTML (example 602 has no link) and 6 against their fixed expectations; and the named GFM extension examples.
  - `# 0022. Projection dialect: standard Markdown, byte-faithful files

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
 boundaries:
    - U+00A0 or U+3000 after an opening `# 0022. Projection dialect: standard Markdown, byte-faithful files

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
, or before a closing `# 0022. Projection dialect: standard Markdown, byte-faithful files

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
, gives text (four inputs);
    - a closing `# 0022. Projection dialect: standard Markdown, byte-faithful files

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
 followed by a digit gives text;
    - plain `$x# 0022. Projection dialect: standard Markdown, byte-faithful files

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
 is math;
    - a lone `=` line inside display math gives an H1 and a paragraph (§4, D24).
  - Front matter: a block with mixed line endings, an earlier `...` and a later `---` closes at the `...`.
  - The view layer's deviations, listed case by case.
- **View cases (Phase 6a).**
  - Each row of survey §1.1.
  - The legacy cases RENDER-BLOCK-001, -INLINE-001, -WHITELIST-001, -RICH-001, -RICH-003, -RICH-004, -LINK-001, -MERMAID-001 and -OUTLINE-001, rewritten.
  - Nested and unknown alerts; `[X]`; a footnote reference with a missing definition; duplicate footnote definitions; a wikilink beside a reference definition.
  - **Comments.**
    - An unclosed comment.
    - A closed comment followed by text on the same line; the text stays visible.
    - Both halves of example 626 (`<!-->`, `<!--->`): assert the visible bytes, the hidden span and the reveal.
  - **Front matter.** Unclosed front matter followed by a heading, a task item and `\(x\)`; all three are recognized.
  - **Fences.** A `math` fence is rendered as math, and no command or template emits one.
  - **Hidden content.**
    - An overflow table cell is visible in diff, including on the deleted side.
    - The keyboard reveal works in a read-only view.
    - NUL is distinguishable from a real U+FFFD at the same source offset.
  - **Failing widgets.** A failing diagram shows its source. Malformed math renders what it can and shows the rest as red source with an error mark; if nothing renders, it shows its source (D84).
  - **Activation.**
    - `javascript:` links are not activatable, including through `\href`.
    - A `#t` fragment stays in the current document.
    - A same-named target in a sibling directory: `x.md#t` in `notes/index.md` opens `notes/x.md` at `#t`.
    - A target outside the repository, including one reached through a symbolic link, is not activatable.
    - A target that changes between the check and the open fails safely.
    - `//host` links are not activatable, and `//host` images have no load action.
- **No automatic remote requests.**
  - When: Phase 6a. Phase 7 runs this gate (D154) before the view is first exposed, together with the safe-view, activation and reveal gates.
  - What is counted: requests for URLs that need a gesture, whatever their host, observed in both the client and the server.
  - The four controls:
    - an absolute HTTPS image on the deployment's own host;
    - an HTTPS image elsewhere;
    - a relative image in the repository;
    - a `//host` image.
  - The checks:
    - opening, scrolling, hovering, moving the caret into a Mermaid block, and server-side rendering trigger zero gesture-needing requests;
    - the two HTTPS images show alt text and URL until their load action, and the load action then works;
    - the relative image loads after its checks;
    - the `//host` image shows alt text and URL, offers no load action, and is never requested;
    - a local Mermaid diagram still previews.
- **File bytes (Phase 3).** Each check reads the real on-disk bytes.
  - **Arbitrary valid UTF-8.** Covers CR, CRLF, mixed endings, BOM, NFD, NUL, U+2028, U+2029, NEL, tabs, and no trailing newline. After publish, a forced rescan and a host restart: the bytes are equal, zero new Ops are counted from the publish, and the Frontier is unchanged.
  - **Non-UTF-8, the cases.** A new file. A tracked file that turns non-UTF-8 at first scan, at the file's path, in the backup path after a crash following the swap, and through a write to an old file descriptor.
  - **Non-UTF-8, retrievable.** Every version the host observed, as §3 defines it (D125), reads back byte for byte, also after a restart: the first read, and a later write through an old file descriptor. Phase 5's restore into an empty directory includes the versions not yet discarded.
  - **Non-UTF-8, while paused.** Zero new Ops are counted from the pause.
  - **Non-UTF-8, after resume.** A valid `V` at the file's path is ingested exactly once. A backup-path case resumes only through explicit recovery, and recovery alone advances no publish record.
  - **Non-UTF-8, Phase 3's list.** Each state, the before-first-publish case and each restart point that Phase 3 defines has its own gate. Each gate asserts the actual files, the record that advances, the external-edit base and the authors. The existing Phase 3 crash gates keep passing.
- **Line-ending ingestion (Phase 3).**
  - Conversions between LF, CR and CRLF in every direction, mixed endings, and a trailing newline added or removed.
  - The Ops are exactly the minimal CR or LF insertions and deletions, within the limits of §2 (D125). For example, `a\r\nb` → `a\rb` deletes only the LF, and the surviving CR keeps its identity.
  - Within the op limit, a search count of 100,000 passes. At 100,001, the save adds no Ops, the document pauses with `TooManyChanges` and the saved bytes can be retrieved unchanged after a restart.
  - Every unchanged character keeps its `(ID, value, author)`, including surviving CR and LF characters.
  - Ambiguous alignment, as §2 defines it, produces a candidate branch. The same change without a concurrent one produces none (D125).
- **Enter rule (Phase 6a).**
  - **Primitive.**
    - Input space: every string of length up to 5 over {`a`, CR, LF}, with every range deleted first, empty or not, and the primitive called at the raw deletion point. That is 6,652 cases, including the 142 empty ranges inside a CRLF.
    - In every case the result has exactly one more logical line break than the text with the range removed.
    - The inserted bytes are the first candidate that satisfies the rule.
    - The inserted characters fall inside a single logical line break.
  - **Editor Enter.** Empty carets snap first, so none is inside a CRLF; selections go to the primitive without snapping. Assert the exact bytes and the final caret, which ends right after the break that holds the inserted characters.
  - **Named example.** `\rX\n` with `X` selected gives `\r\r\n` with the caret at offset 3.
  - **Separate tests.** List continuation and exit (RENDER-RICH-003) are tested with exact bytes.
- **Edits (Phase 6a).**
  - For each syntax-changing command:
    - **Exact output.** Assert the exact replaced bytes in each allowed range, the actual Ops, and the published file. Every other character keeps its `(ID, value, author)`.
    - **Clients.** Tested with emoji and with a UTF-16 client.
    - **Retries.** A retried request lands once.
    - **Same intent twice.** A repeated target-state intent emits no edits; two real clicks are two intents.
  - **Concurrency.** Signed `set_checked` Ops from two offline peers merge and are flagged as an overlap. A stale agent `set_checked` that overlaps gets the new base and creates zero new Ops.
  - **Delimiter conversion.**
    - **Converts:**
      - `\(x\)`;
      - a `\[x\]` on its own lines, and a mid-line `\[x\]`;
      - a `\[…\]` with a lone `=` line, in LF, CR, CRLF and mixed line endings;
      - an indented `\[\text{a`, `    =`, `b}\]`, where only the delimiters change.
    - **Batches:**
      - `\(ok\)` and `\(x\)2` in separate paragraphs: only the first is converted, and the second is reported.
      - `\(ok\)` beside a rejection sample: nothing changes.
      - The same document with only `\(ok\)` selected: only `\(ok\)` is converted.
    - **Keeps byte-identical and reports:**
      - `\(x\)2` and `\( x \)`;
      - `\(a`, `=`, `b\)2`;
      - `\text{a`, `=`, `b}` inside `\[…\]`;
      - a formula only half inside the selection.
    - **Rejects the whole command** on StickyMD's two rejection samples (`$a`, `=`, `c \[b\]` and `\( a`, `=`, `\(b\) c\)`). Rejection means no Op, no Frontier change and no undo entry.
    - **Checks:** the output bytes, the formula ranges, the inner characters' authors and the surrounding text.
    - **Second run:** a second run emits no edits.

Other consequences:

- **Editor line model.** It uses CommonMark line breaks.
- **Live rendering.** ADR 0021 works inside R, and hiding or revealing syntax never changes bytes.
- **Resolved legacy contradictions:**
  - Markdown source export never filters or rewrites user content.
  - Raw HTML outside the allowlist is shown as text.
  - The app never generates private schemes.
- **Follow-ups this ADR does not decide:**
  - Attachments: repository attachments are referenced by relative path; the built-in sync module keeps them outside the ledger (D160). Its spec and naming are separate.
  - Link-to-ID binding and rewriting links on rename (survey R3). That decision must define:
    - what happens when a target is renamed and its old path is reused;
    - what happens when a bound target disappears, or a target is ambiguous;
    - what happens when two devices disambiguate case collisions differently;
    - what a relative-link activation opens once identity binding exists.
  - Phase 6a: the equals-line join's rules (§6).
  - The repository macro file for math (survey R4).
  - See [Phase 3 names](../work/3-names.md) for ignore syntax and §3 for recovery and loss of candidacy.
- **comrak.**
  - The adapter is pinned per release. After an adapter change, the conformance differences are regenerated as a proposal (§4).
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
