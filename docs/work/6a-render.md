# Phase 6a: `deve-render`

- **Phase:** 6a, the library half that D112 starts beside the main line. The other half is `deve-editor` (`6a-editor.md`).
- **Status:** the interface below is a **proposal**. It gets a cross-model review and is accepted before the editor builds on it. Parts that do not depend on it go on (D112, 5).
- **Decided before this spec,** and cited here, not restated: ADR 0020 (the stack), ADR 0021 with D82 to D84 (live rendering, tables, previews, partial math), ADR 0022 §4 to §6 (dialect, activation, edits), ADR 0023 (platform conventions), ADR 0026 (the boundary, one layout, batched calls), D21 (math delimiters), D60 (pages), D66 (clicks and Backspace on a formula, late results), D68 (no measurement before 6a's acceptance), D87 (LaTeX is the reference).
- **Evidence it starts from:** [the live-render spike](../../experiments/live-render-spike/results/RESULTS.md) and [the math coverage check](../research/2026-12-21-math-coverage/README.md).

## Goal

Markdown and math become a laid-out, drawable, queryable page of text. The crate is a library for clients. It knows no engine, no ledger, no editor and no window system, and a host that only renders links this crate alone.

**Report levels (D59).** Everything here can only reach "the library passed". A shell and the whole of Deve are other items.

## Scope

| Part | What lands | Needs |
|---|---|---|
| R1 | Source to blocks: the product dialect, the checked mapping, only changed blocks projected again | nothing |
| R2 | Math: every delimiter, the macro layer, partial rendering, the cache, the formula corpus | nothing |
| R3 | Layout: one set of metrics for text and formulas, bidirectional text, CJK, the height index, visible blocks only | R1, R2 |
| R4 | The display list and its raster, light and dark by theme values | R3 |
| R5 | The view: reveal, companion previews, tables, the inline float, external objects | R3 |
| R6 | Pages: breaking, reflow, the arrangement of pages | R3 |
| R7 | Syntax commands that need the parse: delimiter conversion, `set_checked`, list continuation | R1 |

R7 is in none of the parts of the brief. ADR 0022 puts it here ("Syntax-aware commands compute their edits in `deve-render` with comrak"), so it is named. It adds one output shape to the interface, an edit list against a revision. The Enter *primitive* of ADR 0022 §2 needs no parse and belongs to `deve-editor`.

**Not here:** fetching anything, opening links, decoding images, drawing Mermaid, choosing or finding fonts, the clipboard, key bindings, undo, versions of the ledger, drawing the caret, the selection or marks of authors.

## Dependencies

Default features are off wherever that is possible. "Named" means that ADR 0020 or `docs/architecture.md` §5 names the library.

| Crate | Version | Reason | Memory and size |
|---|---|---|---|
| comrak | `=1.4.0`, no features | Named. The parser of the dialect. 1.4.0 rather than the spike's 1.2.0: 1.3.0 fixes quadratic inputs, one of them with every extension off, and 1.4.0 keeps link reference definitions with their positions | One arena per parse, freed at its end; 0.50 MB of code |
| cosmic-text | `=0.19.0`, `std`, `swash` | Named. Shaping, bidirectional text, line breaking, glyph images | Fonts stay in the host's memory (below); 1.73 MB of code together with tiny-skia |
| tiny-skia | `=0.12.0`, `std`, `simd` | Named. Fills paths into the host's pixel buffer | No memory at rest |
| ratex-parser, ratex-layout | `=0.1.16`, without `mhchem` | Named (RaTeX). 0.1.16 rather than the spike's 0.1.14, because the coverage check ran on it | Caches with a byte budget (R2); 1.09 MB with the fonts. `mhchem` would add 1.80 MB (question 2) |
| ratex-types, ratex-font | `=0.1.16` | RaTeX's own types: the display list, and the font names in it. Already in the tree through ratex-layout | none of their own |
| ratex-katex-fonts | `=0.1.16` | The 20 KaTeX fonts, matched to the metrics that ratex-layout was built with. SIL OFL 1.1 | 0.55 MB of static data in the binary, nothing on the heap |
| unicode-segmentation | `1` | Grapheme boundaries, the legal caret stops. Already in the tree through cosmic-text | static tables |
| thiserror | workspace | Library errors | none |
| proptest | workspace, dev | Property tests | not shipped |

**Left out on purpose:**

- `ratex-font-loader` and `ratex-unicode-font`, which the spike used. They look for system fonts on disk and keep process-wide caches. This crate reads no file and has no global.
- `ab_glyph`. cosmic-text already brings skrifa, which reads the outlines of the same fonts.
- `ropey`. comrak needs one contiguous `&str`.
- `deve-model`. ADR 0026 allows it and nothing here needs it.

The sizes are the growth of a stripped release binary on arm64 macOS that calls each library once (thin LTO, one codegen unit, 2026-12-24).

`FontSystem::new()` of cosmic-text scans the disk. It is never called; a test reads the crate's source for it and for `std::fs`, `std::time`, `std::thread`, `std::env` and `std::net`.

The set compiles for `wasm32-unknown-unknown` and `aarch64-apple-ios` with the pinned toolchain (2026-12-24, `cargo check` of a scratch crate with these dependencies).

## Interface

This section is what `deve-editor` and other hosts build on. Signatures are Rust in outline. No type of comrak, cosmic-text, tiny-skia or RaTeX appears in one.

### Four objects, one authority each

| Object | Owns | Does not know |
|---|---|---|
| `Document` | The text of one revision, and its blocks | Fonts, widths, carets |
| `Resources` | Fonts, the formula cache, the glyph cache | Any document. One is shared by all views of a process |
| `View` | How one pane shows one document: what is revealed, the layout, the scroll anchor, the state of previews | How the text got its value |
| `Layout<'a>` | Nothing. It is a borrow of a view and its document, and answers all queries | |

- **Split mode** is two views on one document. Tabs are many documents with one `Resources`.
- **No callbacks, globals, files, clock or threads.** All types are `Send`. Time comes in as a value.
- **The state is a function of the inputs.** The same sequence of inputs gives the same outputs on every machine with the same fonts. Where no preview is pending or dimmed, the layout depends on the last input alone.

### Text, revisions and positions

```rust
pub struct Revision(pub u64);
pub struct Edit<'a> { pub range: Range<usize>, pub text: &'a str }

impl Document {
    pub fn new(text: String, revision: Revision) -> Result<Self, DocumentError>;
    pub fn edit(&mut self, from: Revision, to: Revision, edits: &[Edit<'_>]) -> Result<(), DocumentError>;
    pub fn reset(&mut self, text: String, revision: Revision) -> Result<(), DocumentError>;
    pub fn text(&self) -> &str;
    pub fn revision(&self) -> Revision;
    pub fn outline(&self) -> impl Iterator<Item = Heading<'_>>;
}
```

- **A position is a UTF-8 byte offset** into the text of one revision, always on a character boundary. UTF-16 and platform units are converted outside.
- **The renderer keeps one copy of the text**, because comrak reads one contiguous string. It changes only by `edit`, so a snapshot and an edit list can never disagree: this replaces the brief's "a snapshot and the edits since the last one". The whole text crosses the boundary only in `new` and `reset`.
- **A revision is a label the host counts up.** It is not a version of the ledger: a client shows text that no version has yet. `to` must be greater than `from`.
- **Edits** are ranges of the old text, ascending and disjoint. Two insertions at one place apply in list order.
- **A refused edit changes nothing:** `Revision { have, given }`, `Range { index }` (out of order, out of bounds, or inside a character), `TooLong` (4 GiB; spans are 32-bit). The host then calls `reset`.

**Affinity.** `Pos { offset, affinity: Before | After }`. One offset has two places on screen at a soft line break, at a change of direction, and where hidden syntax lies between two visible characters. `Before` belongs with the character that precedes the offset, `After` with the one that follows. Everywhere else both give the same place.

### One frame

```rust
impl View {
    pub fn update(&mut self, doc: &Document, res: &mut Resources, input: &Input<'_>) -> Report;
    pub fn prepare(&mut self, doc: &Document, res: &mut Resources, at: usize) -> Result<(), Stale>;
    pub fn advance(&mut self, doc: &Document, res: &mut Resources, blocks: usize) -> Result<Remaining, Stale>;
    pub fn layout<'a>(&'a self, doc: &'a Document) -> Result<Layout<'a>, Stale>;
}

pub struct Input<'a> {
    pub now: Millis,                      // any monotonic origin
    pub settings: &'a Settings,
    pub viewport: Size,                   // logical units
    pub scroll: Scroll,                   // Keep | By(dy) | To { at, align } | Page(n)
    pub camera: Camera,                   // paged view only: zoom, columns, pan
    pub selections: &'a [Selection],      // anchor and head; the first is the main one
    pub pointer_down: bool,
    pub reveal: &'a [Range<usize>],       // extra ranges to show as source
    pub externals: &'a [(ExternalId, External)],
    pub composition: Option<Composition<'a>>,   // OPEN, see below
}

pub struct Report {
    pub stamp: Stamp,                     // revision and generation
    pub scroll: ScrollState,              // anchor, its y, the document's height, whether that is exact
    pub next_update: Option<Millis>,      // wake the view then
    pub remaining: Remaining,             // blocks whose height or page is still an estimate
    pub wanted: Vec<Wanted>,              // images and diagrams whose size is not known
}
```

- **One call per frame** carries everything. `update` lays out the visible blocks and about one screen on each side.
- **Settings** are compared with the last ones, so there is no second way to set them:
  - `mode`: `Live`, `Source` or `Preview`; `table`: `Cell` (default) or `Whole` (D82);
  - `flow`: `Scroll`, or `Pages` with paper and margins;
  - `metrics`: every size, spacing and font family, which change the layout;
  - `palette`: every colour, which changes only the painting;
  - `macros`: definitions that go before every formula.

  Nothing has a compiled default colour or size (ADR 0023). The crate's tests carry a theme of their own.
- **The scroll position is an anchor in the text**, with the distance of its line from the top of the viewport. Heights far away are estimates, so an absolute position would jump when one is corrected; the spike did so. The view keeps the anchor through edits, reveals and corrections. It moves only when the input says so, when its text is deleted (then to the place the deletion left), or at the ends of the document.
- **`next_update`** lets the host own the timer of coalesced previews.
- **`advance`** does background work, such as the first page breaks of a long document, in portions counted in blocks. The crate has no clock to stop itself with.
- **`externals`**: the host loads images and draws diagrams under ADR 0022 §5. The view asks once for each in `wanted`, gets a size, `Failed` or `Blocked`, and reserves the rectangle. Pixels never enter this crate.

### What is revealed

The view decides this, from the selections and the block structure. The editor never derives it again; it can read it with `Layout::revealed`.

| The caret or a selection touches | Shown as source, in `Live` |
|---|---|
| A paragraph, a heading, a line of a list item or a quote | Its source line, extended over every inline construct that crosses the end of that line, so nothing is shown in half |
| Display math, a `math` fence, a Mermaid fence | The whole block, with its companion preview below |
| A fenced or indented code block, front matter, an HTML block, a reference definition | The whole block |
| One table cell | That cell; or the whole table with a preview, by the setting |
| More than one cell of a table | The whole table, without a preview |

- A heading keeps its line height, revealed or not.
- `Source` reveals everything, `Preview` nothing. Only `Live` has previews and the float. There is at most one of them, and only for an empty main selection.
- **`pointer_down` freezes the whole set** at its value when the pointer went down. D84 asks for this when a selection leaves a cell. Freezing everything is one rule instead of two, and no line moves under a pointer that is dragging.
- **`reveal`** serves review, diff, and the keyboard reveal in read-only views (ADR 0022 §5). It shows no preview and gives no write access.
- **Line breaks inside a paragraph** are kept in `Live` and flow together in `Preview`. If `Live` joined them, revealing one line would break the paragraph anew and move all the text below. This follows the legacy behaviour and the spike.

### Queries

All of them read the same layout, in coordinates of the viewport and logical units. `Layout` borrows view and document, so neither can change while it is in use. `View::layout` returns `Stale` when the view was last updated for another revision. A host in another language keeps the `Stamp` and gets the same answer.

```rust
impl Layout<'_> {
    pub fn caret(&self, at: Place) -> Result<Rect, NotLaidOut>;
    pub fn hit(&self, point: Point) -> Hit;                       // a legal stop, and what lies there
    pub fn step(&self, from: Pos, step: Step) -> Result<Pos, NotLaidOut>;
    pub fn line(&self, at: Pos) -> Result<Line<'_>, NotLaidOut>;  // range, rectangle, displayed text
    pub fn lines(&self) -> impl Iterator<Item = Line<'_>>;        // for screen readers and tests
    pub fn rects(&self, range: Range<usize>, out: &mut Vec<Rect>);
    pub fn beside(&self, at: Pos, side: Side) -> Option<Object>;  // the replaced object a caret touches
    pub fn revealed(&self) -> &[Range<usize>];
    pub fn paint(&self, out: &mut DisplayList);
}
```

- **A query never lays out and never guesses.** Outside the laid-out part it returns `NotLaidOut`; the host calls `prepare` for that offset and asks again. `rects` returns the visible part only.
- **Legal caret stops are decided here:** grapheme boundaries of the displayed text, both ends of a replaced object, and one stop for source offsets that hidden syntax merges. `hit` and `step` return nothing else. `Step` is `Left`, `Right` (as seen on screen), `Previous`, `Next` (in the text), `Up { x }`, `Down { x }`, `LineStart`, `LineEnd`. Movement by words is the editor's, over the source text; it snaps with `step`.
- **`Hit`** names a `Target` when one is there: a link, an image, a task box, a formula, a footnote, a page. A link carries its class by ADR 0022 §5 (`Web`, `Mail`, `Relative`, `Fragment`, `Inert`). The class is a property of the text; checking that a relative target lies inside the repository is the host's.
- **D66:** `hit` on a rendered formula gives its nearer edge and the target. `beside` tells the editor that Backspace would reach a formula. Moving the caret there reveals the source, and no key deletes a formula whole.

### Painting

`DisplayList` is one batch of flat arrays: glyph runs, glyphs, rectangles, paths, external rectangles, and the order to paint them. The caller keeps the value and its memory from frame to frame. It has two layers, **backgrounds** and **content**: the host paints the first, then its own selections and marks from `rects`, then the second, then the caret. Colours are already resolved from the palette.

`raster::draw(&DisplayList, &mut Resources, Target)` paints a layer with tiny-skia into the host's `&mut [u8]`. A host with its own painter reads the arrays instead.

### Fonts

`Resources::new(fonts, limits)`. A font is `Arc<dyn AsRef<[u8]> + Send + Sync>` with a face index, so a host can hand over a mapped file: a system CJK font of 100 MB must not be copied to the heap. The order of the list is the order of fallback. A face with unusable metrics is refused by index; the spike met one with infinite advances. The fonts of formulas are built in.

### Edit lists

R7's commands return `Plan { revision, edits, skipped }`, where `edits` are the smallest replacements, in the form that `Document::edit` takes, and `skipped` names what was left alone and why. The crate never applies a plan. The editor sends it like any other edit.

### Open: composition

The composition interface is **not** frozen (D68, D112): it waits for the input probes. Provisionally:

- `Composition { replaces: Range<usize>, text: &str, selection: Option<Range<usize>> }`. The text is laid out in place of `replaces` and never enters `Document`. An empty text is a composition too; it does not mean "cancelled".
- Its line is shown as source, and the float is hidden (D84).
- A place inside the uncommitted text is not an offset of the source, so it has its own address: `Place::Source(Pos)` or `Place::Composition(usize)`. `caret` takes both, so that a candidate window can be placed. `hit` can return both.

Nothing else depends on this section.

### Reserved, not built

- **Glyph measurements from the host** (ADR 0026, "One layout"). They would enter at one place, the shaping of a run in R3. Built when a host needs it.
- **Showing current source while a parse is late** (D66, 3). Parsing is synchronous. `Document` does not depend on `View` or `Resources`, so a host can run it on another thread. Whether that is needed is known at 6a's measurement, not before (D68).
- **Damaged regions** for repainting only what changed.
- **A line of text with formulas outside a document,** for titles in the file tree and the outline.

## R1: source to blocks

### From text to blocks

1. **Splice.** The edits go into the one `String`, last first.
2. **Front matter** is recognised here by ADR 0022 §4, not by comrak, whose delimiter lines may end in spaces. The rest is parsed with its offset.
3. **comrak parses the whole rest, once.** A partial parse is not safe: the budget for expanded references depends on the length of the whole text (joint record of the spike).
4. **Blocks.** Every source line belongs to exactly one block, and the blocks are in order. A block is a leaf (paragraph, heading, code, display math, HTML, table, rule, reference definition, front matter, the marker line of an alert, blank lines) with the path of its containers.
5. **Spans and marks.** Inside a block, spans partition its *bytes*. A leaf of comrak's inline tree gives a span. A byte that no leaf covers is syntax, so it is hidden: delimiters, link targets, the `> ` in the middle of an emphasis, a cell beyond the header. Nothing is lost silently, because the partition is checked. Marks are nested ranges over the spans: emphasis, code, links, images, rows, cells, the box of a task.

| Span | Displayed as |
|---|---|
| Text | The source bytes themselves |
| Decoded | A replacement: an entity, a line ending in a code span, the rest of a tab |
| NUL | U+FFFD, and still distinct from a real one |
| Hidden, Comment | Nothing |
| Break | A soft break, a hard one, `<br>`, or the end of a line of code |
| Math, Footnote | One object, U+FFFC in the displayed text |

**The mapping is checked, not trusted.** The displayed text of every text node, code span, formula and code block is rebuilt from the source and compared with what comrak says. If a block fails, it is shown as source and counted. The tests require the count to be zero on all their inputs.

### Where the product differs from comrak

| Rule (ADR 0022 §4) | comrak 1.4.0 | The adapter |
|---|---|---|
| Unicode whitespace next to a `$` | Tests ASCII only | Below |
| Alerts at top level, the first line is the marker alone | Accepts nesting and a title | Its extension is off; the adapter reads the first line of a top-level quote |
| An autolink starts after whitespace, `*`, `_`, `~`, `(` or a line start | Does not check it for `http://` | The link becomes text again |
| Front matter | Allows trailing blanks | Recognised here |
| The first word of a fence's info is exactly `math` | Leaves it to the reader | Read here |

**Undoing an acceptance needs a second look.** After a wrongly accepted `$…$` or link, the rest of the paragraph has to be read again: in ``$`` U+00A0 `x$y$`, the formula is `y`. The adapter shows comrak a copy in which the byte that opened the wrong construct is `%`, which means nothing in any place, and parses once more. Offsets do not move, and the displayed text always comes from the real source.

- **The failed `$` before it are masked too.** comrak pairs a `$` only with the next unescaped one, and gives up if that pair fails. If only the wrong one were masked, an earlier one that has already failed would find a partner behind it.
- **A form feed in place of the whitespace does not work,** although it looks simpler: comrak 1.4.0 does not count U+000C as a blank beside a `$`, and before a `$` it would turn `-` U+00A0 into a list marker.
- **The number of parses is bounded** by 8. Each one settles at least the first wrong construct of every paragraph at once. What is still wrong after the last becomes text where it stands. A wrong link without inline syntax in it is undone in place at once, and so are e-mail addresses.

**Known limits:**

- If the label of a reference link contains a `$` that is text, a wrong formula later in the same paragraph is undone in place, and what follows it is not read again. Masking the label would lose the link.
- After more than seven wrong pairs in one paragraph, the same.
- `mailto:a@b.c` and `xmpp:a@b.c` stay text, because a `:` stands before the address (ADR 0022 §4, example 602's rule). The specification at tag 0.29.0.gfm.13 has no such example.

**An alert is read as GitHub reads it,** from the finished paragraph: the first line of the first paragraph of a top-level quote is the marker, blanks after it aside. So `> [!NOTE]` followed by an indented line gives a paragraph, not code.

### Incremental, and equal to fresh

New spans are written to one reused buffer and compared with the old block found at the same place through the edits. Equal means equal in every field; there is no hash. An equal block keeps its memory and its identity, and a view keeps its layout.

| Per edit, for `n` bytes, `B` blocks, `S` spans | Time | Memory allocated |
|---|---|---|
| New text, line starts | O(n) | the new text; the line table only grows |
| Parse | O(n), one pass, or up to 8 where the dialect overrules comrak | comrak's arena, freed at the end; a masked copy of the text if there is a second pass |
| Extract and compare | O(n + S + B), times the depth of the containers | none, once the buffers have grown |
| A changed block | O(its size) | one box and at most five lists |

**Invariant:** after any sequence of edits, the blocks equal those of a new document with the same text.

### Tests of R1

- **Conformance** (ADR 0022 §4), `source/tests/conformance.rs`. The base configuration gives the specification's HTML for all 652 examples. For the product configuration, a writer that exists only in the tests makes HTML from *our* blocks, spans and marks, not from comrak's tree: 646 examples give the official HTML and 6 their fixed expectation. So the counts test what the product uses. Example 12 is one paragraph of escaped characters, in which only `\[\\\]` is a formula; its fixed expectation has the rest as well.
- **The dialect,** `source/tests/dialect.rs`: all 23 GFM examples of tables, task items, strikethrough and extended autolinks, copied from the specification; front matter; alerts; footnotes; comments and `<br>`; every delimiter of a formula. Every case that overrules comrak also shows that comrak alone gets it wrong.
- **`$` against a small reference scanner** written from the text of the ADR: all 55,987 strings of up to six letters over `$`, `a`, `1`, space, U+00A0 and `\`.
- **Properties,** `source/tests/properties.rs`, over random documents made of 84 difficult pieces, with fixed seeds: the spans partition the bytes and no block falls back to its source; the mapping is ordered, stays on character boundaries and round-trips; where the adapter does not overrule comrak, our HTML equals comrak's; after every edit the blocks equal those of a new document, and a kept identity means the same source and the same block. A heavy run (`--ignored`, in release) has a hundred times the cases.
- **Counts,** `source/tests/counts.rs`: one key in 1,000 paragraphs builds 1 block, compares 1,999 and parses once. Changing a definition builds the blocks that use it. 24 hostile texts of up to 240,000 characters are read.
- **Negative controls:** the partition check, the mapping check and the comparison are each shown to reject a wrong input. In addition, 13 defects were planted by hand one at a time on 2026-12-24 (a rule left out, a stale block kept, a line counted wrongly). The tests caught 12. The thirteenth showed that a rule was not needed, and it was removed. The next heavy run then found a fault in the code that the rule had hidden: an address that ends in `>`. It is fixed and has its own case.

## R2: math

- **Delimiters** of D21, each with its kind: `$…$`, `$$…$$`, `` $`…`$ ``, a `math` fence, `\(…\)`, `\[…\]`. The text of a formula comes from the source, without the prefixes of quotes and lists.
- **The macro layer.** Definitions that RaTeX lacks and that a macro can express are set on its macro table. They are not put before the formula's text, so the positions in an error stay those of the source.
- **Partial rendering** (D84): an unknown command becomes red text and the rest renders; open groups are closed for the rendering only; what still cannot be read is red source; the error mark stays. The number of parses per formula has a fixed bound.
- **No silent mistakes.** A character without a glyph gets a visible box and the error mark. Input that RaTeX accepts and draws wrongly is repaired by the macro layer or marked.
- **The cache** is keyed by environment, text and kind, with a byte budget. The size of the text is not in the key: a layout is in em.
- **Ported code** keeps its origin (StickyMD's commit and path, RaTeX's), its licence file and its tests (D22).

**The corpus** is `docs/research/2026-12-21-math-coverage/corpus.txt`, 115 formulas. Each has a recorded state: `right`, `partial`, `wrong` or `unsupported`. A change for the worse fails. "RaTeX accepts it" is not a state: six formulas were accepted and drawn wrongly, and each has a geometric test of its own. **The comparison with LaTeX was made by eye** and is not repeated by a program; row `math_corpus_latex` stands for it.

## R3 to R7

Each gets its section here before its code. What is fixed now:

- **R3:** a formula is a box in the same shaping pass as the text (the spike's method); no second engine breaks lines. The height index answers "which block is at y" and "where is block b" in O(log B). Layout of the visible part is O(visible).
- **R5:** a pure function of the inputs. The preview interval is one constant, set by trial.
- **R6:** breaking is compared with a plain reference over random heights. Every page takes at least one line or object, so no input makes empty pages without end. Columns, zoom and pan are a map from page to screen and never reach the breaker.
- **R7:** the gate cases of ADR 0022 ("Delimiter conversion", "Edits").

## Boundaries

- Only `crates/deve-render/`, this file, its rows in `flows.toml`, and the workspace manifest and lockfile.
- `deve-editor` may depend on this crate, never the reverse.
- No code from winc except from `v0.1.970` (D80).

## Acceptance

```bash
cargo fmt --all --check
cargo clippy --locked -p deve-render --all-targets -- -D warnings
cargo test --locked -p deve-render
crates/deve-render/scripts/check-boundary.sh
cargo check --locked -p deve-render --target wasm32-unknown-unknown
cargo check --locked -p deve-render --target aarch64-apple-ios
```

### Rows of the matrix

D86 allows new rows for build boundaries and external evidence, not for library tests. So conformance, the mapping, breaking and the corpus states are tests of `cargo test`, and the matrix gets four rows, all `planned`:

| Row | Promise | Due |
|---|---|---|
| `render_dependency_tree` | A host that links `deve-render` gets no `deve-core`, `deve-ledger` or `redb`, and no network library (ADR 0026) | R1 |
| `render_builds_wasm` | It builds for `wasm32-unknown-unknown` | R1 |
| `render_builds_ios` | It builds for `aarch64-apple-ios` | R1 |
| `math_corpus_latex` | The corpus, drawn by this crate and by LaTeX, side by side and judged (D87) | R2 |

**They are not in `flows.toml` yet.** The tool looks for the item of a `due` in `docs/work/<phase>.md`, so phase `6a` needs a file `docs/work/6a.md`. That file serves both lines of 6a and is outside this item's boundary. With it, the rows go in as one block.

Latency (p99 of typing and scrolling, 100,000 characters) and the views of a real shell belong to the whole of 6a, not to this item.

## Docs

This file, in the same commit as the behaviour. What other documents need, for the session that owns them:

- `docs/work/6a.md`: an index with the headings `R1` to `R7` and those of the editor.
- `docs/architecture.md` §5: `deve-render` does not depend on `deve-model`. O5 can be closed with comrak 1.x.
- `rust-toolchain.toml` and CI: the iOS target, if its row should run there.
- The product's notices: the licences under `crates/deve-render/licenses/`.

## Questions for the owner

Each has a recommendation, and the work goes on with it where it can be taken back.

1. **comrak 1.4.0** in place of the versions the ADR measured (0.59, 1.0.0-rc.1). *Recommended*, if the counts of ADR 0022 hold unchanged; a different set would be a change under its §7.
2. **RaTeX 0.1.16, and `mhchem` left off.** *Recommended.* `mhchem` serves only `\ce{…}` and brings `regex` and `fancy-regex`, 1.80 MB in all, more than the rest of math. One formula of the corpus uses it and is `unsupported` without it. The UI inventory plans chemistry as a plugin. Turning it on later is one word in the manifest.
3. **Four direct dependencies that no ADR names:** `ratex-types`, `ratex-font`, `ratex-katex-fonts`, `unicode-segmentation`. *Recommended.* Only the fonts add to the build.
4. **Two specifications in the repository.** The gate needs the 652 examples of CommonMark and 23 of GFM. Both texts are CC BY-SA 4.0 and this repository is MIT. *Recommended:* keep them under `crates/deve-render/tests/fixtures/`, each with its source and licence, for tests only, never in a binary. The first is the unchanged file of npm `commonmark-spec` 0.31.2, SHA-256 `257c41ad…4b80`; the second holds only the 23 examples, from github/cmark-gfm at tag 0.29.0.gfm.13.
5. **Line breaks inside a paragraph** stay visible in live rendering and flow together in the preview ("What is revealed"). *Recommended.*
6. **Gaps in math** (D87 brings them here before 6a builds on them):
   - Macros for what macros can do: a built-in table. *Recommended*, and started in R2.
   - `multline`, `flalign`, `\intertext`, `\cline`, `\multicolumn`, `@{…}`, `\tensor`, `\qty`: they need changes in RaTeX. *Recommended:* patches offered upstream; until they are merged, partial rendering shows them with a mark. No fork now.
   - The hollow 1 (`\mathbb{1}`): *recommended,* one outline of our own, since no built-in font has it.
   - Numbering across a document with `\label` and `\eqref`, `tikzcd`, and a macro file per repository: *recommended,* not in 6a. `Settings::macros` already takes such a file's text.
7. **Fonts for text.**

   | | What ships | For | Against |
   |---|---|---|---|
   | A | Only the formula fonts (0.55 MB, OFL) | Small; the text looks like the system | Looks and breaks differently on each platform; the browser has no fonts to hand over |
   | B | A, plus Latin and monospaced text fonts (such as Inter and JetBrains Mono, both OFL) | Latin text and code look the same everywhere | Sizes to be checked; mixed with the system's CJK |
   | C | B, plus a Simplified Chinese font (such as Source Han Sans SC, OFL) | The same everywhere, also page breaks | Several MB for each weight, and more memory |

   *Recommended:* A for the desktop and mobile shells, and the decision for the browser with O2. The crate takes any of them. Two devices agree on page breaks only with C.
