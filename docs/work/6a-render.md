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
| ratex-types, ratex-font, ratex-lexer | `=0.1.16` | RaTeX's own types: the display list, the font names in it, and the tokens that a macro is made of. Already in the tree through ratex-parser and ratex-layout | none of their own |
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

1. **Splice.** The new text is built in one pass into a new `String`, which takes the place of the old one. So a key in a long document copies all of it once inside this crate, and every byte moves once however many edits there are. No text crosses the boundary for it. The length is summed with checks and the memory is reserved before anything changes; a text that this platform cannot hold is `TooLong`.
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

**Where comrak is overruled, the crate reads the block itself.** comrak cannot be told of the first and the third rule, and after a `$…$` or a link that the dialect refuses, the rest of the paragraph reads differently: in ``$`` U+00A0 `x$y$`, the formula is `y`. comrak reads from left to right and only ever accepts too much. So a block whose tree holds no refused construct was read rightly, and comrak's reading stands. A block or cell that holds one is read by `reader.rs`, once, from left to right, with the two rules in place. Its labels, targets and formulas come from the text itself.

- **What it is.** The algorithm of the CommonMark appendix with the limits and choices of comrak 1.4.0, from which it is ported (BSD-2-Clause, `licenses/LICENSE-comrak`), for the constructs of the dialect. About 1,250 lines, with `scan.rs` for the tokens and `content.rs` for the lines of a block without their prefixes.
- **Why it can be trusted.** It has a second set of rules, for tests only: comrak's own. With these it must read *every* paragraph as comrak does. And with the dialect's rules, used for every paragraph, it must agree with the product, which uses it only where comrak is overruled; this shows that no refused construct is missed. Both hold on all short texts over seven alphabets and on random ones ("Tests of R1").
- **In doubt it is used.** A footnote reference with a `$` in its label is read again, because comrak drops what it read inside. This costs time only, since the two agree.
- **One difference that stays.** Both readers may expand references to as many bytes as the document has (100,000 at least), each on its own account. In a document that uses them up, a block read here can show a link that comrak would not have expanded any more. The total is bounded by twice the allowance.

Ways that were tried or considered, and why not:

| Way | Why not |
|---|---|
| Show comrak a copy in which the refused byte is another one, and parse again (the first version) | The other byte leaks: into labels (a false link), into TeX, into targets that then have to be found again. A chain of refused constructs needs as many parses as it is long |
| The same with whitespace of the same length | It leaks in the same places, and moves the ends of bare targets, `<…>`, attributes, hard breaks and closing `#` |
| Read one paragraph again with placeholders for all refused `$` | A placeholder breaks tokens that may hold a `$`, and which `$` are refused is known only as one reads |
| A patch to comrak (about 10 lines) | A fork to maintain for two conditions. It could be offered upstream, and would then make `reader.rs` unnecessary |
| This reader for every paragraph | Less code in the product, since the undoing and the realignment of comrak's inlines go. A fault in it would then reach every text and not a few. Possible later |

**A limit of the rule itself:** `mailto:a@b.c` and `xmpp:a@b.c` stay text, because a `:` stands before the address (ADR 0022 §4, example 602's rule). The specification at tag 0.29.0.gfm.13 has no such example.

**An alert is read as GitHub reads it,** from the finished paragraph: the first line of the first paragraph of a top-level quote is the marker, blanks after it aside. So `> [!NOTE]` followed by an indented line gives a paragraph, not code.

### Incremental, and equal to fresh

New spans are written to one reused buffer and compared with the old block found at the same place through the edits. Equal means equal in every field; there is no hash. An equal block keeps its memory and its identity, and a view keeps its layout.

| Per edit, for `n` bytes, `B` blocks, `S` spans | Time | Memory allocated |
|---|---|---|
| New text, line starts | O(n) | the new text; the line table only grows |
| Mapping of the edits (`Document::map`) | O(edits) | the last 8,192 changes and replacements, at most about 200 KB; a change with more is kept while it is the last one |
| Parse | O(n), one pass | comrak's arena, freed at the end |
| Blocks where the dialect overrules comrak | O(their bytes + m log m) for m marks; the definitions are collected once if there is such a block | their content without prefixes, their tokens and marks, the definitions |
| Extract and compare | O(n + S + B), times the depth of the containers | none, once the buffers have grown |
| A changed block | O(its size) | one box and at most five lists |

**Invariant:** after any sequence of edits, the blocks equal those of a new document with the same text.

`reset` compares the old and the new text from both ends. What lies between the first difference and the last counts as one replacement, for the blocks as well as for the mapping.

### Tests of R1

- **Conformance** (ADR 0022 §4), `source/tests/conformance.rs`. The base configuration gives the specification's HTML for all 652 examples. For the product configuration, a writer that exists only in the tests makes HTML from *our* blocks, spans and marks, not from comrak's tree: 646 examples give the official HTML and 6 their fixed expectation. So the counts test what the product uses. Example 12 is one paragraph of escaped characters, in which only `\[\\\]` is a formula; its fixed expectation has the rest as well.
- **The dialect,** `source/tests/dialect.rs`: all 23 GFM examples of tables, task items, strikethrough and extended autolinks, copied from the specification; front matter; alerts; footnotes; comments and `<br>`; every delimiter of a formula. Every case that overrules comrak also shows that comrak alone gets it wrong. The findings B9 to B12 of the review of `ecb8b36c9` have their cases here; all of them fail on that commit (2026-12-25).
- **`$` against a small reference scanner** written from the text of the ADR: all 55,987 strings of up to six letters over `$`, `a`, `1`, space, U+00A0 and `\`.
- **The reader against comrak, both ways,** `source/tests/readers.rs`: by comrak's rules it gives comrak's blocks, and the product gives what the reader gives for every block. On all texts of up to 4 or 5 letters over five alphabets of delimiters and one of addresses, and on random paragraphs in 15 kinds of containers with 7 kinds of ends, lazy lines and tabs included. A test shows that the random texts hold every construct. Beyond the suite's 30,000 cases of each of the four random properties, 1,500,000 of each ran once on 2026-12-25 before the scanners were rewritten to count their steps, and 300,000 of each on the code as it is. The heavy form (3,000,000 each) has not run yet.
- **Linear work:** for 10,000 random texts "beginning, piece repeated, middle, second piece repeated, end", the bytes looked at grow by at most the factor of the length, between 100 and 400 repetitions. What is asked of comrak for a new entity or character is not in that count; it is about 40 bytes each time.
- **The mapping of positions,** `changes.rs`: against a model in which every character has a number, over several steps, for both affinities; and the order of places is kept.
- **Properties,** `source/tests/properties.rs`, over random documents made of 84 difficult pieces, with fixed seeds: the spans partition the bytes and no block falls back to its source; the mapping is ordered, stays on character boundaries and round-trips; where the adapter does not overrule comrak, our HTML equals comrak's; after every edit the blocks equal those of a new document, and a kept identity means the same source and the same block. A heavy run (`--ignored`, in release) has a hundred times the cases.
- **Counts,** `source/tests/counts.rs`: one key in 1,000 paragraphs builds 1 block, compares 1,999 and reads none again. Changing a definition builds the blocks that use it. 24 hostile texts of up to 240,000 characters are read.
- **Negative controls:** the partition check, the mapping check and the comparison are each shown to reject a wrong input. In addition, 13 defects were planted by hand one at a time on 2026-12-24 (a rule left out, a stale block kept, a line counted wrongly). The tests caught 12. The thirteenth showed that a rule was not needed, and it was removed. The next heavy run then found a fault in the code that the rule had hidden: an address that ends in `>`. It is fixed and has its own case.
- **Negative controls of the reader, the mapping and the lengths:** 32 defects were planted by a script one at a time on 2026-12-25. The tests caught 30. The other two were a nested bracket that no longer rules out a label, which costs time and changes no result, and a scan that does not count its steps. The linear test now also nests its pieces and counts looked-up labels, every scanner has a test of its count, and both defects are caught.

## R2: math

`Engine` in `src/math/` turns a formula into glyphs, lines and outlines in em, with its own box, and keeps the results. The text of a formula comes from R1: every delimiter of D21, without the prefixes of quotes and lists.

| File | What it does |
|---|---|
| `macros.rs` | Commands and environments that RaTeX lacks or reads wrongly, on its macro table. Nothing is put before the text, so the places in an error stay those of the source |
| `tree.rs` | Corrects what RaTeX accepts and would draw wrongly, between its parser and its layout |
| `recover.rs`, `structure.rs` | Reads a formula with errors (D84) |
| `formula.rs` | From RaTeX's display list to ours: colours as roles, equation numbers apart, glyphs of the host's fonts, a box for a missing one |
| `cache.rs` | Results by definitions, source, style and equation number, with a budget in bytes; the one used longest ago goes first. Ported from StickyMD (MIT, `licenses/LICENSE-StickyMD`) |
| `../target.rs` | The class of a target by ADR 0022 §5, for the links of Markdown and of math |

The rest is written for this crate. One function, the walk over RaTeX's tree in `tree.rs`, follows RaTeX's own (MIT, `licenses/LICENSE-RaTeX`).

### Reading a formula with errors

A formula is read as it stands. If RaTeX reports an error, a copy is repaired and read again:

1. At once: what is open is closed at the end of its cell or of the text, `\left` and `\right` without a delimiter get an empty one, and a half-typed `\begin{…` or a stray `}` becomes red.
2. For each error after that: an unknown command draws its own name in red, together with all other unknown ones; a missing argument is empty; what still cannot be read is its source in red.
3. The mark stays, the source is never changed, and what draws nothing but red is shown as source by the host.

**Bound:** 16 readings of one formula. **Termination:** each repair either adds an insertion, at most three at one place, or gives up a stretch of the source, and nothing is repaired inside of what was given up. RaTeX's own limits end a formula whose macros expand without end, and that is not tried again.

**No silent mistakes.** `\sqrt&` and `\frac{a}\\` are errors in TeX, but RaTeX takes the end of the cell as the argument; the tree is checked for it. The two ends of an environment are compared as they were written, since `cases*` is drawn as `cases` and RaTeX would take one for the other. A number of columns in `*{…}` that is none, or too large, is an error. Whatever ends up red carries the error mark. Six characters that RaTeX has metrics for are missing from its fonts and go to the host. A character that no font has is a visible box and an error.

| Per formula of `n` bytes | Readings | Layouts | Time beside RaTeX's own | Memory |
|---|---|---|---|---|
| Stored | 0 | 0 | one hash of the source, O(n), and O(1) | none |
| Correct | 1 | 1, or 2 if it needs the host's fonts | O(n + nodes of the tree) | the result, counted against the budget |
| With errors | at most 16 | the same | O(n · log n) for each reading, with the levels of nesting as a factor, at most 64 | the same, and a repaired copy of the source for each reading |

`Work::looks` counts the units and repairs that are looked at. A test asks for at most 4 for each reading and byte in 15 kinds of repeated text, at 200 and at 800 repetitions, and for at most 8 in 400 random ones. The first version went through all units at the end of every cell: 503,004 looks for 500 cells and 8,012,004 for 2,000 (B17).

The store finds, adds and drops one entry in O(log entries). The host is asked for the size of a character once for each layout, however often it stands there.

**Definitions** are known by their place in memory, so they mean the same to every engine. An engine holds the last eight texts, and the formulas of an older one go with it.

A source over 64 KiB is shown as source, and definitions over 64 KiB are not used.

**Links in formulas.** `\href` and `\url` keep their target, its class and a rectangle in the coordinates of the formula. RaTeX drops the target and draws the content blue. Here the content is in the ink of links, the target is out of the picture, and the rectangle travels through the layout as a background in a reserved colour, so it is moved and scaled with what it surrounds. A colour that a writer chooses cannot be one of the reserved ones.

**Bold is bold.** Where no bold font exists, a sign is drawn four times, a little apart. An outer `\boldsymbol` leaves it so; before, each level multiplied the items by four.

### LaTeX is the reference (D87)

The corpus is the 115 formulas of [the coverage study](../research/2026-12-21-math-coverage/corpus.txt), and beside it 88 short formulas, one or more for each command that this crate adds or corrects. The tables `src/math/tests/corpus.txt` and `commands.txt` record for each the state, the size of its box, what is drawn, and the size that LaTeX gives. Any change fails a test.

| State | Corpus | Meaning |
|---|---|---|
| `Clean` | 106 | Drawn, no mark |
| `Marked` | 7 | Drawn in part, or only near to LaTeX, with the error mark |
| `Failed` | 2 | The source is shown |

- **Marked:** 025 `multline` and 027 `flalign` (they need the width of the line; drawn as `gather` and `align`), 031 `\intertext` (a row of the display, not text at the margin), 041 `@{…}` (ignored), 042 `\cline` and `\multicolumn` (approximated), 073 (Chinese in `\text`; the test host has no font), 107 `\ce` (`mhchem` is off).
- **Failed:** 034, a lone `\eqref`; 091, `tikzcd`.
- The coverage study found 25 refused and 6 drawn wrongly by RaTeX 0.1.16 alone.

**Three comparisons with LaTeX:**

- **By eye** (2026-12-24, by Claude alone): all 203 pictures side by side with pdflatex. No formula in state `Clean` is wrong; the small differences are below. LaTeX gave no usable picture for 067, 073, 093, 095, 108, 114 and the two `\DeclareMathOperator` of the short ones, so those were judged without it.
- **By the size of the box:** 187 formulas of which LaTeX can give one, measured by `scripts/latex-sizes.py` with pdflatex (TeX Live 2026). A test compares width, height and depth. Every length may differ by 0.2 em. Beyond that a width may be 2 % more or 12 % less, because LaTeX has a wider font for scripts and KaTeX makes the same letters smaller. The 20 that differ by more are listed in `tests/corpus.rs`, each with its reason, and the test fails if one of them comes near without leaving the list.
- **By the place of each sign:** 136 letters, digits and rules of 34 formulas, from the DVI file that LaTeX makes (`scripts/latex-places.py`, `tests/places.txt`). Nothing in that table comes from this crate. Baselines agree to 0.01 em. Across, a sign agrees to 0.01 em in a formula without scripts and to 0.23 em in one with them, for the reason above. Five formulas differ by more and are listed in `tests/places.rs`.

**Small differences that stay:** arrows with text have a shortest and a longest form; `\dddot` has wider dots; `\sideset` puts the width of the right scripts on the left too; the two left scripts of `\prescript` begin at one line and do not end at one; a root sign and what `\left` stretches are not bold in `\boldsymbol`; `\mod` in a line of text has the space of a display; `\bra{a}\ket{b}` are two brackets, which `physics` joins; the index of a root stands 0.16 em closer to its stroke; what is below a brace stands 0.09 em closer to it; the rows of `smallmatrix` are 0.03 em further apart; a space in `\text` is 0.25 em wide and not 0.33 em.

### Tests of R2

- **Recovery,** `tests/recovery.rs`: exact pictures and exact numbers of readings for what is unknown, open, missing or unreadable. Of the 7,375 beginnings of the corpus formulas, as they appear while one types, 6,165 put something on the page that is not red: 936 without a mark and 5,229 with one. 25 are right and draw nothing, and 1,185 are shown as source. No one takes more than 11 readings. (The number given before, 6,195, counted those that draw nothing, and lines without a width.)
- **Fonts and numbers,** `tests/fonts.rs`, `tests/engine.rs`: a font reaches everything inside it, operators keep their space, colours are roles, equation numbers stand aside and are counted, a wrong text of definitions is not used and its error is kept, a formula defines nothing for the next.
- **Meaning,** `tests/meaning.rs`: `\providecommand` leaves what is defined; all 361 pairs of 19 names of environments; wrong numbers of columns.
- **Links,** `tests/links.rs`: targets, classes and rectangles, these against sizes that the source states; a link changes no size; no written colour makes one.
- **Cost,** `tests/cost.rs`: the counts above.
- **Counts:** a stored formula is neither parsed nor laid out. The limits stand in the tests as numbers, not as the constants they check.
- **Hostile input,** `tests/hostile.rs`: random pieces, damaged corpus formulas, and formulas made to hurt end within the bound with finite sizes. A heavy run (`--ignored`, in release) has 400,000 of them. On 2026-12-24 it found a repair inside of a stretch that was already given up, which panicked. That is fixed, has its own cases, and the invariant is asserted in debug builds.
- **Negative controls:** 26 defects were planted by hand one at a time on 2026-12-24, such as a macro that is not marked, a key without the style, or a cell that swallows the next. The tests caught 25. The bound on the columns that `*{n}{…}` writes out was not watched; it has a test now, which catches that defect.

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
cargo test --release --locked -p deve-render --lib -- --ignored    # the heavy suites
```

### Rows of the matrix

D86 allows new rows for build boundaries and external evidence, not for library tests. So conformance, the mapping, breaking and the corpus states are tests of `cargo test`, and the matrix gets three rows, all `planned` and due with this item:

| Row | Promise |
|---|---|
| `render_dependency_tree` | A host that links `deve-render` gets no other crate of this workspace, no store and no network library (ADR 0026): `scripts/check-boundary.sh` |
| `render_portable_builds` | It builds for `wasm32-unknown-unknown` and `aarch64-apple-ios` |
| `math_corpus_latex` | The corpus, drawn by this crate and by LaTeX, side by side and judged by two reviewers (D87) |

**They are not in `flows.toml` yet.** The tool looks for the item of a `due` in `docs/work/<phase>.md`, so phase `6a` needs a file `docs/work/6a.md`, outside this item's boundary. With it, the rows go in as one block.

Latency (p99 of typing and scrolling, 100,000 characters) and the views of a real shell belong to the whole of 6a, not to this item.

## Docs

This file, in the same commit as the behaviour. What other documents need, for the session that owns them:

- `docs/work/6a.md`: an index that names the items `6a-render` and `6a-editor`. The acceptance tool cuts a `due` at its first hyphen, so the file needs a heading, or a first cell of a table, that is `6a` or begins with `6a` and a blank.
- `docs/architecture.md` §5: `deve-render` does not depend on `deve-model`. O5 can be closed with comrak 1.x.
- `rust-toolchain.toml` and CI: the iOS target, if its row should run there.
- The product's notices: the licences under `crates/deve-render/licenses/` (StickyMD's and RaTeX's MIT, and the OFL of the KaTeX fonts with the notice that stands in each font file).

## Questions for the owner

Each has a recommendation, and the work goes on with it where it can be taken back.

1. **comrak 1.4.0** in place of the versions the ADR measured (0.59, 1.0.0-rc.1). *Recommended*, if the counts of ADR 0022 hold unchanged; a different set would be a change under its §7.
2. **RaTeX 0.1.16, and `mhchem` left off.** *Recommended.* `mhchem` serves only `\ce{…}` and brings `regex` and `fancy-regex`, 1.80 MB in all, more than the rest of math. One formula of the corpus uses it and shows its source in red without it. The UI inventory plans chemistry as a plugin. Turning it on later is one word in the manifest.
3. **Five direct dependencies that no ADR names:** `ratex-types`, `ratex-font`, `ratex-lexer`, `ratex-katex-fonts`, `unicode-segmentation`. *Recommended.* Only the fonts add to the build.
4. **Two specifications in the repository.** The gate needs the 652 examples of CommonMark and 23 of GFM. Both texts are CC BY-SA 4.0 and this repository is MIT. *Recommended:* keep them under `crates/deve-render/tests/fixtures/`, each with its source and licence, for tests only, never in a binary. The first is the unchanged file of npm `commonmark-spec` 0.31.2, SHA-256 `257c41ad…4b80`; the second holds only the 23 examples, from github/cmark-gfm at tag 0.29.0.gfm.13.
5. **Line breaks inside a paragraph** stay visible in live rendering and flow together in the preview ("What is revealed"). *Recommended.*
6. **Gaps in math** (D87 brings them here before 6a builds on them). After R2 no fork of RaTeX and no patch to it is needed for the corpus. What is left:
   - **`multline`, `flalign`, `\intertext`** need the width of the line. They are drawn near to LaTeX and carry the error mark. *Recommended:* the width comes in with R3, and the mark goes then.
   - **`@{…}`, `[t]` and `[b]` of arrays, `\cfrac[l]`, the thickness of `\overbracket`** are ignored, with the mark; `\cline`, `\multicolumn` and `\smashoperator` are approximated, with the mark. *Recommended:* leave them so.
   - **The commands of `physics`** are built in with the meaning of that package: `\dv`, `\pdv`, `\dd`, `\qty`, `\abs`, `\norm`, `\order`, `\ev`, `\comm`, `\bra`, `\ket`, `\braket`, `\grad`. A definition of the user replaces them. *Recommended:* keep this list, and add to it only what the owner uses.
   - **Equation numbers:** the engine is told how many equations came before a formula and says how many it numbered, so numbering through the document and inside of one formula are both possible. *Recommended:* through the document, as in LaTeX. An equation inserted at the top then lays out the later numbered ones again. `\tag` stands at the margin. `\label` is accepted and draws nothing; `\ref` and `\eqref` show the name in red, since no number is known. *Recommended:* references between formulas are a separate decision, not in 6a.
   - **`tikzcd`**, and a macro file for each repository: *recommended,* not in 6a. `Settings::macros` already takes such a file's text.
   - **The hollow 1** of `\mathbb{1}`, `\mathbbm{1}` and `\mathds{1}` is an outline drawn for this crate, since no built-in font has it. *Recommended.*
7. **Fonts for text.**

   | | What ships | For | Against |
   |---|---|---|---|
   | A | Only the formula fonts (0.55 MB, OFL) | Small; the text looks like the system | Looks and breaks differently on each platform; the browser has no fonts to hand over |
   | B | A, plus Latin and monospaced text fonts (such as Inter and JetBrains Mono, both OFL) | Latin text and code look the same everywhere | Sizes to be checked; mixed with the system's CJK |
   | C | B, plus a Simplified Chinese font (such as Source Han Sans SC, OFL) | The same everywhere, also page breaks | Several MB for each weight, and more memory |

   *Recommended:* A for the desktop and mobile shells, and the decision for the browser with O2. The crate takes any of them. Two devices agree on page breaks only with C.
