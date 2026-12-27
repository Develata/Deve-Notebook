# Phase 6a: `deve-render`

- **Phase:** 6a, the library half that D112 starts beside the main line. The other half is `deve-editor` (`6a-editor.md`).
- **Status:** R1 through R8 are built on the integration branch. At `39e691bb9` all 13 heavy library checks passed in release on Linux arm64. The [R1 record](#tests-of-r1) gives the workload and memory conditions. Two other ignored functions write tables and pictures for review. The app checks and phase acceptance remain open. [L1](#l1-a-line-outside-of-a-document) was added on 2026-12-27 and reviewed by Codex on the same day; [its nine findings](#review-of-l1) are taken in. D127 accepts the interface. The final code review covers the interface and subsequent repairs together. The first two reviews took place on 2026-12-25.
  - Codex on `ecb8b36c9`: 18 blockers, eight of them in the interface.
  - Two fresh Opus agents on `03e086ce5`, one for the interface and one for the code. The one for the interface found two blockers, the one for the code four (a panic, the end of a comment, `\providecommand`, unfinished definitions). Each of the four failed a new test first. All findings are taken in below, but for one that is a known limit now. **This was no cross-model review:** the agents are of the same model family as the author. Codex's safety filter had stopped its run after nine minutes, without a report.
- **Decided before this spec,** and cited here, not restated: ADR 0020 (the stack), ADR 0021 with D82 to D84 (live rendering, tables, previews, partial math), ADR 0022 §4 to §6 (dialect, activation, edits), ADR 0023 (platform conventions), ADR 0026 (the boundary, one layout, batched calls), D21 (math delimiters), D60 (pages), D66 (clicks and Backspace on a formula, late results), D68 (no measurement before 6a's acceptance), D87 (LaTeX is the reference), D127 (what this crate draws, and with what).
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
| R7 | Syntax commands that need the parse: delimiter conversion, `set_checked`, list continuation | R1; built after R3 |
| R8 | Equation numbers through the document, `\label`, `\ref` and `\eqref` (D127) | R2, R3; built after R3 and before R5 |
| L1 | A line of text outside of a document, for the desktop shell ([6b-4](6b.md#what-other-crates-lack), D152) | R3, R4 |

R7 is in none of the parts of the brief. ADR 0022 puts it here ("Syntax-aware commands compute their edits in `deve-render` with comrak"), so it is named. It adds one output shape to the interface, an edit list against a revision. The Enter *primitive* of ADR 0022 §2 needs no parse and belongs to `deve-editor`.

**Not here:** fetching anything, opening links, decoding images, drawing Mermaid, choosing or finding fonts, the clipboard, key bindings, undo, versions of the ledger, drawing the caret, the selection or marks of authors.

## Dependencies

Default features are off wherever that is possible. "Named" means that ADR 0020 or `docs/architecture.md` §5 names the library.

| Crate | Version | Reason | Memory and size |
|---|---|---|---|
| comrak | `=1.4.0`, no features | Named. The parser of the dialect. 1.4.0 rather than the spike's 1.2.0: 1.3.0 fixes quadratic inputs, one of them with every extension off, and 1.4.0 keeps link reference definitions with their positions | One arena per parse, freed at its end; 0.50 MB of code |
| cosmic-text | `=0.19.0`, `std`, `swash` | Named. Shaping, bidirectional text, line breaking, glyph images | Fonts stay in the host's memory (below); 1.73 MB of code together with tiny-skia |
| tiny-skia | `=0.12.0`, `std`, `simd` | Named. Fills paths into the host's pixel buffer | No memory at rest |
| ratex-parser, ratex-layout | `=0.1.16`, without `mhchem` | Named (RaTeX). 0.1.16 rather than the spike's 0.1.14, because the coverage check ran on it | Caches with a byte budget (R2); 1.09 MB with the fonts. `mhchem` would add 1.80 MB and stays off (D127) |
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

The set compiles for `wasm32-unknown-unknown` and `aarch64-apple-ios` with the pinned toolchain (2026-12-24, `cargo check` of a scratch crate with these dependencies; 2026-12-25, of this crate with R3 and R8).

## Interface

This section is what `deve-editor` and other hosts build on. Signatures are Rust in outline. No type of comrak, cosmic-text, tiny-skia or RaTeX appears in one. The signatures for editing actions await R7. "Sequences" shows for each blocker of the reviews which calls went wrong and what they give now.

### Four objects, one authority each

| Object | Owns | Does not know |
|---|---|---|
| `Document` | The text of one revision, its blocks, and the way to it from earlier revisions | Fonts, widths, carets |
| `Resources` | Fonts, the formula cache, the glyph cache, the state of images and diagrams | Which views exist. One is shared by all views of a process |
| `View` | How one pane shows one document: what is revealed, the layout, the scroll position, previews | How the text got its value |
| `Layout<'a>` | Nothing. It borrows a view and its document, and answers all queries | |

- **Split mode** is two views on one document. Tabs are many documents with one `Resources`.
- **A view belongs to one document for life.** Another document gets another view.
- **No callbacks, globals, files, clock or threads.** All types are `Send`. Time comes in as a value.
- **The state is a function of the inputs.** The same sequence of inputs gives the same outputs on every machine with the same fonts. Where no pointer is down and no preview is pending or dimmed, what is revealed and laid out depends on the last input alone.
- **No call panics on what a host passes in,** and none corrects it silently: it is refused with an error that says why, and nothing has changed. `Point`, `Size`, `Delta` and the zoom are made by constructors that refuse numbers which are not finite, and sizes that are negative, so no later call has to.

### Text, revisions and positions

```rust
pub struct TextRevision(pub u64);
pub struct DocumentId(/* opaque */);                                     // Clone, Eq
pub struct Edit<'a> { pub range: Range<usize>, pub text: &'a str }
pub struct Pos { pub offset: usize, pub affinity: Affinity }             // Before | After

impl Document {
    pub fn new(text: String, revision: TextRevision) -> Result<Self, DocumentError>;
    pub fn edit(&mut self, from: TextRevision, to: TextRevision, edits: &[Edit<'_>]) -> Result<(), DocumentError>;
    pub fn reset(&mut self, text: String, revision: TextRevision) -> Result<(), DocumentError>;
    pub fn map(&self, from: TextRevision, at: Pos) -> Option<Pos>;
    pub fn id(&self) -> &DocumentId;
    pub fn text(&self) -> &str;
    pub fn revision(&self) -> TextRevision;
    pub fn outline(&self) -> impl Iterator<Item = Heading>;
}
```

- **A position is a UTF-8 byte offset** into the text of one revision, on a character boundary. UTF-16 and platform units are converted outside.
- **Every character boundary is a valid position**, for `caret`, for `Input::selections` and everywhere else, also inside of hidden syntax or of a grapheme. A change by somebody else can leave the caret there, and the editor cannot know. "Stops" says where such a caret is shown.
- **The renderer keeps one copy of the text**, because comrak reads one contiguous string. A client that also has a rope holds the text twice. It changes only by `edit`, so a snapshot and an edit list can never disagree. The whole text crosses the boundary only in `new` and `reset`. *Inside*, `edit` copies all of it once ("Limits that are known").
- **A `TextRevision` is a label the host counts up** with every change of the text on screen. It is not a version of the ledger, nor the editor's name for a confirmed text, which has another type for that reason. `to` must be greater than `from`.
- **A `DocumentId` is made by `Document::new`.** No host has to invent one, and two documents of a process never share one, also if they show the same file at the same `TextRevision`.
- **Edits** are ranges of the old text, ascending and disjoint. Two insertions at one place apply in list order.
- **A refused edit changes nothing:** `Revision { have, given }`, `Range { index }` (out of order, out of bounds, or inside a character), `TooLong` (4 GiB, as spans are 32-bit, or more than the platform can hold). The host then calls `reset`.

**Affinity.** One offset has two places on screen at a soft line break, at a change of direction, and where hidden syntax lies between two visible characters. `Before` belongs with the character that precedes the offset, `After` with the one that follows. Everywhere else both give the same place. When text is inserted at a position, `Before` stays in front of it and `After` goes behind it.

**The document owns the way between revisions,** and nobody else keeps it. `map` says where a position of an earlier revision is now. It follows the *edits*, which say more than the two texts: a character typed into a row of equal ones is one place and not another.

- **It lives with the document and not with a view.** Each view remembers the revision it was last updated for and asks from there, so two panes can follow at different times and neither takes anything from the other.
- **Its length has a bound:** the last 8,192 changes, or fewer if they have more than 8,192 replacements together. The last change is always kept whole, also if it replaced more places than that. The memory is stated under "Incremental, and equal to fresh".
- **Beyond it the answer is `None`,** never a guess. `reset` counts as one replacement, from the first difference to the last one, so positions outside of it survive.

### Stamps

```rust
pub struct Stamp { /* document, revision, view, generation */ }          // Clone, Eq, with getters
pub enum Stale {
    Document,
    View,
    NoLayout,
    Revision { have: TextRevision },
    Generation { have: u64 },
}
```

**An answer is good for the stamp it was given under.** `update` returns the stamp of what is on screen, and `View::layout` hands out a layout only for that one. A `Need` carries it, and a `Plan` its document and revision. `Input` and `Document::map` take offsets and name only a revision: `update` checks that the document is at it, and `map` that the document had it. Whether an offset is of this document nobody can check, since it has no name on it. A host keeps the two together.

They are checked in this order:

| What differs | What is still good | What the host does |
|---|---|---|
| `Document` | Nothing | It has mixed up two tabs |
| `View` | Offsets | Asks the right pane for points and rectangles |
| `NoLayout`: the view had no `update` yet, or none since `follow` | Offsets, after `Document::map` | Calls `update` |
| `Revision` | Offsets, after `Document::map` | Maps them, asks again |
| `Generation` | Offsets | Takes the current stamp, asks again for points and rectangles |

**Under one stamp an answer never changes.** The only step that can happen is from `NotLaidOut` to an answer; `NotBroken` ends with an `update`, which gives a new stamp. The generation counts the updates of a view after which any query could answer otherwise. A host in another language, which cannot borrow, passes the stamp back with each call and gets the same answers.

### One frame

```rust
impl View {
    pub fn new(doc: &Document) -> Self;
    pub fn update(&mut self, doc: &Document, res: &mut Resources, input: &Input<'_>) -> Result<Report, UpdateError>;
    pub fn follow(&mut self, doc: &Document) -> Result<Anchor, Stale>;                    // a hidden pane
    pub fn prepare(&mut self, doc: &Document, res: &mut Resources, need: &Need) -> Result<(), Stale>;
    pub fn advance(&mut self, doc: &Document, res: &mut Resources, blocks: usize) -> Result<Progress, Stale>;
    pub fn stamp(&self) -> Option<&Stamp>;            // None before the first update, and after follow
    pub fn layout<'a>(&'a self, doc: &'a Document, stamp: &Stamp) -> Result<Layout<'a>, Stale>;
}

pub struct Input<'a> {
    pub now: Millis,                      // any monotonic origin
    pub revision: TextRevision,           // the text that the offsets below are of
    pub settings: &'a Settings,
    pub viewport: Size,                   // logical units
    pub scroll: Scroll,
    pub selections: &'a [Selection],      // anchor and head, each a Pos; the first is the main one
    pub pointer_down: bool,
    pub reveal: &'a [Range<usize>],       // extra ranges to show as source
    pub composition: Option<Composition<'a>>,   // OPEN, see below
}

pub struct Progress { pub remaining: usize, pub unread: usize, pub wanted: Vec<ExternalId> } // as in Report

pub enum Scroll {
    Keep,
    By(Delta),
    To { at: Pos, align: Align },
    Page(u32),                            // from 0
    Around(Point),                        // keep what is under this point, for a zoom
}

pub enum UpdateError {
    Stale(Stale),
    Offset { offset: usize },             // any offset of the input: outside the text, or inside a character
    Backwards { index: usize },           // a range of `reveal` that ends before it begins
    NoPages,                              // Scroll::Page in the flow Scroll
}

pub struct Report {
    pub stamp: Stamp,
    pub anchor: Anchor,                   // Kept | Reset
    pub scroll: ScrollState,
    pub next_update: Option<Millis>,      // wake the view then
    pub remaining: usize,                 // blocks that advance has not laid out yet
    pub unread: usize,                    // formulas whose equation numbers are not counted yet
    pub wanted: Vec<ExternalId>,          // images and diagrams to load, those on screen first
}
```

- **One call per frame** carries everything. `update` lays out the visible blocks and about one screen on each side. It refuses offsets of another revision than the document has.
- **Settings** are compared with the last ones, so there is no second way to set them:
  - `mode`: `Live`, `Source` or `Preview`; `table`: `Cell` (default) or `Whole` (D82);
  - `flow`: `Scroll`, or `Pages` with paper, margins, columns, the gap between pages, and zoom;
  - `metrics`: every size, spacing and font family, which change the layout;
  - `palette`: every colour, which changes only the painting;
  - `macros`: definitions that go before every formula.

  Nothing has a compiled default colour or size (ADR 0023). The crate's tests carry a theme of their own.
- **`next_update`** lets the host own the timer of coalesced previews.
- **`advance`** does background work, such as the first page breaks of a long document, in portions counted in blocks. The crate has no clock to stop itself with.
- **Neither `prepare` nor `advance` changes the stamp or any answer given under it.** What they find out about heights and breaks is kept aside and enters with the next `update`. Until then also `exact` stays as it was, and a block that `prepare` laid out stands where the estimates put it.

### The scroll position

**The view owns it, the host only sends movements.** There is no pan beside it: panning a page is `By`, and how far a view is scrolled is in the report, not in the input.

```rust
pub struct ScrollState {
    pub content: Size,
    pub offset: Point,                    // of the viewport in the content
    pub exact: bool,                      // false while a height above or below is an estimate
    pub pages: Option<Pages>,             // Pages { count: u32, exact: bool }
    pub jump: Option<Jump>,               // Jump { page: u32, state: Pending | Arrived | NoSuchPage }
}
```

- **One line stays where it is:** the line of the main selection's head while it is on screen, otherwise the first visible one. That can be a row in which no caret stands, of the text in place of a long image. Heights far away are estimates, and an absolute position would jump when one is corrected; the spike did so. Reveals, previews, late sizes, changes by others and corrected heights all move the other lines around this one. It moves only by `Scroll`, when its text is deleted (then to the place the deletion left), or at the ends of the document.
- **It follows the edits** by `Document::map` with `After`. If the way is too long, `Report::anchor` says `Reset`: the view then shows the line that has the old offset, cut to the length of the text. A host that knows better sends `To`.
- **A hidden pane** needs no layout. `follow` moves its anchor along and drops its layout, in O(replacements since the last call); the next `update` makes a new one. A host that calls it now and then never sees a `Reset`; one that does not may see it after 8,192 changes.
- **A jump to a page** goes where the page is by what is known. `jump` is `Pending` until its place is exact, and the view keeps the top of that page in place while `advance` finds the breaks above. Then it is `Arrived`, or `NoSuchPage` if the document turns out to be shorter; the last page is shown in that case. The view goes there once: from then on one line stays as always, also if another text changes what is on that page. `jump` goes on to say how it ended until the next movement. That also ends one that is pending, and so does a press (D146), also as the first update of a view; another text area or other settings do not. The flow `Scroll` is one of these: it reports no jump, and the one that is pending goes on when the pages are back. A page is not an error of the call, because a host cannot know the count before it is exact.

### What is revealed

The view decides this, from the selections and the block structure. The editor never derives it again; it can read it with `Layout::revealed`.

| The caret or a selection touches | Shown as source, in `Live` |
|---|---|
| A paragraph, also in a list item or a quote | Its source line, and every line that an inline construct reaches from there, so nothing is shown in half |
| A heading | The whole heading, with the line under it if it has one |
| Display math | Its lines, as in a paragraph |
| A `math` fence, a Mermaid fence | The whole block |
| A thematic break, the marker of an alert | Its line |
| A fenced or indented code block, front matter, an HTML block, a reference definition | The whole block |
| A table, with the whole selection inside of one cell | That cell; or the whole table, by the setting |
| A table otherwise | The whole table |

- **This is decided from the offsets as they were given.** Stops ("Queries") are those of the display that results. So a search that puts the caret into a hidden comment opens it.
- **The last two rows look at the whole selection,** not at how many cells it touches. A selection from the last cell into the next paragraph touches one cell and has left it (D84).
- A heading keeps its line height, revealed or not.
- `Source` reveals everything, `Preview` nothing. Only `Live` has previews.
- **`reveal`** serves review, diff, and the keyboard reveal in read-only views (ADR 0022 §5). It shows no preview and gives no write access.
- **Line breaks inside a paragraph** are kept in `Live` and flow together in `Preview`. If `Live` joined them, revealing one line would break the paragraph anew and move all the text below. This follows the legacy behaviour and the spike.

**Two previews, each at most once** (ADR 0021, D82 and D83). They are different things and can be there together:

| | `Layout::companion()` | `Layout::float()` |
|---|---|---|
| Of | The block with the caret: display math, a diagram, or a table shown as whole source | The inline formula with the caret, in a line or in a table |
| Place | Below its source, and takes space | Below the last visual line of the formula's source, or above the first; takes no space |
| Questions | `hit`: its links and images, and else the place in the source that it shows. `links`: its links, where its source ends. No other question leads into it, so `Up` and `Down` pass it by | None. `hit` looks through it |
| Composition | Stays | Hidden |

**A preview is there while the main selection lies inside of its object.** That is how "while the caret is inside" (ADR 0021) is meant (D127): a selection has its head there too, and selecting a letter of a formula with the keyboard must not take the preview away and move the text below. **One exception:** a selection that is not empty and not inside of one cell has no table preview (D84). A caret keeps it anywhere in the table, also where there is no cell, as in the line `|---|` or before the first `|`.

Both return `Option<Preview>` with the source range, the rectangle, and whether it is current, waiting, dimmed, or a short error. They are queries about the viewport: `None` means that no such preview is on screen.

**One that is not current shows an earlier text, and is a picture of it.** It waits for its interval or, as a diagram, until the picture of the new source is `Ready` or `Failed`; or it is dimmed, the last good result. Until the next result is there it keeps its content and its size, so the text below moves once and not twice. A place in it goes through `Document::map`, or to the start of the block if the way is too long. It has no links and no objects, since their source may have changed.

**While the pointer is down, nothing on screen moves but by scrolling.** That is one rule for all of it. From the first `update` with `pointer_down` to the first one without:

- **Held** as it was at the last `update` before: what is revealed, whether there is a companion and a float, their contents, the sizes of images and diagrams, the equation numbers, the page breaks, and with these every answer of `hit`. The pointer was pressed on that layout. So a press ends a jump that is pending: it would take that text away, now or after the release (D146). A page that is asked for meanwhile is shown where it is by what is known, and that jump is not pending either.
- **Still done:** scrolling, also by itself at an edge. Blocks that come into view are laid out under the held rules and are then held too. A height that turns out other than estimated moves what is off the screen. A page keeps what is on it and its column. One that comes in above over text that was an estimate is filled from its lower end. So it is full, and only the first page of the text can be short and stand further to the right until the release (R6, "While the pointer is down").
- **On release** everything that waited applies in one update, around the line of the selection's head.
- **An edit by somebody else** cannot wait in the view, since a held layout of another text would give wrong offsets. The blocks that it changes are laid out again, still by the held rules, whose ranges follow by `map`. The line of the selection's head stays. If the way is too long to follow, the hold ends with the `Reset`. Deve's own editor keeps such an edit back until the release, but for 10 seconds at most (D146), and not if an edit of the user's own can leave before: then what waits is shown first. So the rule is for these two cases, and for hosts that do not wait.
- **Settings and the viewport** are the host's own and apply at once.

### Numbers, labels and references

Equation numbers run through the document, and `\ref` and `\eqref` name them (D127). Both come from **one table for a document and its `macros`.** It is part of the view, since the macros are a setting. What it is made of, the reading of each formula, lies in `Resources`, so a second pane reads nothing again.

**What a formula says about itself,** wherever it stands: how many numbers it takes, and for each label the row that it names, as "the k-th number of this formula" or as the text of its `\tag`. This depends on its source and the macros and on nothing else. So an edit reads only the formulas of the blocks that it changed.

**What the table adds:** the first number of each formula, which is one more than all numbers before it, and with it the number of each label. That is one pass over the formulas in the order of the text.

- **It is filled from the top.** What stands before the first formula that is not read is final. A number is known if every formula before its own is read, and a label if its formula's number is. That a label does not exist is known only when every formula is read.
- **Only a formula that can take part is read for it:** one with `\begin` or `\tag` in its source, or every one if the macros have such a command. The others have no number and no label.
- **`update` reads the next 64** that are not read, in order. It reads those on screen too, to draw them, and finds them again when their turn comes. So a document with few equations has all its numbers in the first frame, and an edit far away does not empty the numbers on screen for a moment. The rest is `advance`'s, which reads all formulas before it lays out a block, because heights depend on them. In its portions a block that is read counts like one that is laid out. The 64 is a constant that 6a's measurement checks.
- **`unread`,** in the report and in the progress, is how many are left. While it is not 0, some numbers are missing.
- **It counts what the text says, not what is on screen.** A formula that is shown as source keeps its numbers, and its companion shows them. `Source` draws no formula, reads none for this, and reports 0.

| In the text | What is shown |
|---|---|
| A number that is not known yet | Nothing. The place at the margin is empty |
| `\ref{a}`, `\eqref{a}` with a known label | `3` and `(3)`; for a row with `\tag{T}` or `\tag*{T}`, `T` and `(T)`. Upright, in any formula, also in a line of text |
| The same, and it is not known yet whether or where `a` is | Nothing |
| The same, and there is no `a` | `a` or `(a)` in red, with the error mark |
| A label in a row without a number, or outside of every row | Nothing, and it names nothing. So a reference to it is one to a label that does not exist |
| Two labels in one row | Both name its number, and the formula has the error mark, since `amsmath` reports an error |
| **A label that is defined twice** | **The first one counts.** Every formula that defines it again has the error mark |
| A number, a `\tag` or an environment with numbers in a line of text | It takes no number, and the formula has the error mark. LaTeX reports an error |
| `\tag{\ref{a}$'$}`, a reference inside of a `\tag` | Only earlier labels count, both where the tag is drawn and where it is referred to. Other keys are red (D130) |

LaTeX was asked for these cases (TeX Live 2026, 2026-12-25). What differs:

- **Two labels in one row:** LaTeX reports an error and forgets the first.
- **Two equal labels:** LaTeX warns and takes the last. Here the first counts, as for link definitions and footnotes in Markdown. Then a reference is final as soon as the first label is read, and does not change when `advance` comes to another one.
- **References inside of tags:** LaTeX follows them in both directions, over several runs. Here every value is made of earlier ones, so there is no circle and one pass is enough.
- **A label in `equation` with `\notag`** names nothing here, as in the other environments. LaTeX gives it the number that the next equation gets too.
- **An empty row after the last `\\`** takes a number in LaTeX and is drawn. Here it does not exist, as in KaTeX, unless it has a label or a `\tag`.

**A `\tag` takes no number from the count:** after (2) and (T) comes (3).

**When a number changes,** an `update` lays out again:

- the formulas whose own numbers read otherwise now. An equation that is inserted at the top changes all later ones;
- the lines and formulas with a reference that reads otherwise now, wherever they stand;
- nothing else. A formula with neither is found in the store.

Those on screen are laid out in that `update`, around the line that stays. The others count in `remaining`, and their old heights are estimates until then. So `exact` is true only with every number in its place, and an export that waits for it has them all.

Under one stamp the table does not change either: what `advance` and `prepare` read enters with the next `update`. While the pointer is down, the table is held like everything else. A formula that an edit by somebody else brings in or changes meanwhile has an empty number until the release.

**Not offered:** `subequations`, `\numberwithin` and `\setcounter`; references in the text outside of formulas; and a reference is no link to its equation.

### Images and diagrams

`Resources` holds one table of them for the process. The crate loads nothing and sees no pixels.

```rust
pub struct ExternalId(/* opaque */);                                     // never used again in one Resources

pub enum ExternalState { Wanted, Loading, Ready { size: Size }, Failed, Blocked }

impl Resources {
    pub fn external(&self, id: ExternalId) -> Option<External<'_>>;       // document, kind, class, target or source, state
    pub fn externals(&self, document: &DocumentId) -> impl Iterator<Item = ExternalId>;
    pub fn set_external(&mut self, id: ExternalId, state: ExternalState) -> Result<(), ExternalError>;
    pub fn forget(&mut self, document: &DocumentId);
}
```

- **Identity** is the document, the kind and the target or the diagram's source *as written*, not a place in the text. An image that moves keeps its id. Another image at the same place has another one, so a late answer for the first cannot be taken for the second. If the first comes back by undo, its answer is there.
- **Asked once for all panes.** `wanted` is every entry of the document that is in the state `Wanted` and that a view shows, in every report of every view and of `advance`, until the host sets another state. An image that is still in the text but shown as source is not asked for. The state is the memory, so no report can be lost and no second pane asks again.
- **What may not be loaded is never wanted.** An entry begins by the class of its target (ADR 0022 §5):

  | Class | Begins as | After that |
  |---|---|---|
  | A diagram, `Relative` | `Wanted` | The host's checks of the repository and of permissions lead to `Loading` or `Blocked` |
  | `Web` | `Blocked`: alt text, address and a load action | Only the host, on an explicit gesture, sets `Loading` |
  | `Mail`, `Fragment`, `Inert` | `Blocked` | `set_external` refuses any other state: there is no load action |

- **Only the host changes a state:** a retry after `Failed` is `Loading` again, and a file that changed is `Ready` with its new size. A new size moves the layout by the rules above.
- **The host learns an id** from `wanted`, from `hit` and `beside` (an `Object` that is an image or a diagram names it; for a diagram shown as its source only `hit` has one), from the display list, and from `externals` for all of a document that a view has met. The gesture on a blocked image is a `hit` on it.
- **A size that is not known is not exact.** `Wanted` and `Loading` stand in the layout with a size from the metrics, and `exact` is false for all that depends on it. `Ready`, `Failed` and `Blocked` are settled. A block with a size that came after its layout counts in `remaining` again.
- **`forget`** drops a document's entries when it is closed. Until then an entry stays while a view shows it. Of the others the oldest go beyond a limit. An answer for one that is gone is an error without effect.

### Queries

All of them read the same layout, in coordinates of the viewport and logical units. `Layout` borrows view and document, so neither can change while it is in use.

```rust
impl Layout<'_> {
    // About a place in the text, wherever it is:
    pub fn snap(&self, at: Pos) -> Result<Pos, QueryError>;                    // to a stop
    pub fn caret(&self, at: Pos) -> Result<Caret, QueryError>;                 // a Place, see "Open: composition"
    pub fn step(&self, from: Pos, step: Step) -> Result<Pos, QueryError>;
    pub fn line(&self, at: Pos) -> Result<Line<'_>, QueryError>;               // range, rectangle, displayed text
    pub fn passage(&self, at: Pos) -> Result<Passage<'_>, QueryError>;         // displayed text without its wraps, and the way back
    pub fn beside(&self, at: Pos, side: Affinity) -> Result<Option<Object>, QueryError>;
    pub fn page(&self, number: u32) -> Result<Page, QueryError>;               // Page { number, range, rect, exact }
    pub fn paint_page(&self, number: u32, out: &mut DisplayList) -> Result<(), QueryError>;
    // About the viewport, which is always laid out:
    pub fn hit(&self, point: Point) -> Hit<'_>;
    pub fn lines(&self) -> impl Iterator<Item = Line<'_>>;                     // for screen readers and tests
    pub fn links(&self) -> impl Iterator<Item = Link<'_>>;                     // for the keyboard and screen readers
    pub fn rects(&self, range: Range<usize>, out: &mut Vec<Rect>) -> Result<(), QueryError>;
    pub fn pages(&self) -> impl Iterator<Item = Page>;
    pub fn companion(&self) -> Option<Preview>;
    pub fn float(&self) -> Option<Preview>;
    pub fn revealed(&self) -> &[Range<usize>];
    pub fn paint(&self, out: &mut DisplayList);
}

pub enum QueryError {
    NotLaidOut(Need),                     // call prepare with it, then ask again
    NotBroken,                            // page and paint_page: the breaks up to it are not known; advance, then update
    NoSuchPlace,                          // outside the text, inside a character, or beyond the last page
}
pub struct Caret {
    pub rect: Rect,                       // in the viewport, as everywhere
    pub x: f32,                           // from the left edge of the text area, without zoom; for Up and Down
    pub exact: bool,                      // whether rect is
}
pub struct Passage<'a> {
    pub text: &'a str,
    pub at: usize,                        // where the place is in it, in bytes
    /* private */
}
impl Passage<'_> { pub fn places(&self, range: Range<usize>) -> [Pos; 2]; }     // of a part of `text`
pub struct Object { pub range: Range<usize>, pub kind: ObjectKind }
pub enum ObjectKind { Formula, Image(ExternalId), Diagram(ExternalId), TaskBox { checked: bool }, Footnote }
pub struct Hit<'a> { pub at: Pos, pub object: Option<Object>, pub link: Option<Link<'a>> }
pub struct Link<'a> { pub range: Range<usize>, pub class: TargetClass, pub target: &'a str, pub rect: Rect }
```

- **"Not laid out", "not broken yet" and "nothing there" are different answers** in every query. The first group can meet a place without a layout and says so; the second is about the viewport and has an answer for every input. No query lays out, and none guesses.
- **A `Need` is the question itself,** with its stamp. `prepare` lays out until the question has an answer, also if it leads over several blocks that show nothing. So the same query under the same stamp then succeeds, and one round is enough. What is prepared stays at least until the next `update`. It costs the block of the place, for `step` and `snap` also the ones after it up to the next stop, and for `paint_page` those of one page. It never looks for page breaks: that can take the whole document, so it is `advance`'s, in portions, and the answer until then is `NotBroken`.
- **`hit` takes every point.** One outside the text goes to the nearest line and there to the nearest stop. If no sheet on screen has a line, as when a preview fills one or the screen is beside the last sheet, it is the nearest of all, by its distance in both directions. A point outside of the screen then counts as the one at its edge.
- **`caret` outside the screen** gives the rectangle where it would be. `exact` is false while a height between it and the screen is an estimate or, in `Pages`, a break. To bring it on screen, the host sends `Scroll::To`: that goes to where the caret stands, for a place between two paragraphs too, which can be on another page.
- **`Caret::x` is about the text and not about the screen.** It counts from the left edge of the text area in which the place stands: that of its page in `Pages`, that of the flow in `Scroll`. All pages have the same one. So it is right also where `rect` is not exact, and no pan, zoom or change of the column changes it. The editor keeps the one from before the first key and gives it to each `Up { x }` and `Down { x }`.
- **`rects`** gives the visible part of a range, so an empty result means that nothing of it is on screen.

**Stops.** A stop is a boundary between two graphemes of the displayed text at which an offset of the source lies. `hit`, `step` and `snap` return nothing else.

- **A replacement is one piece.** `&fjlig;` shows `fj`, and there are stops before and after it but none between. The same goes for a formula, an image and every other object. `rects` for a part of a replacement is the rectangle of the whole.
- **Hidden syntax makes one stop out of several offsets.** In `a**b**` between `a` and `b` it has two names: `{1, Before}`, the end of what precedes, and `{3, After}`, the start of what follows. `step` never goes from one name to the other; `hit` gives the one on the side of the character that was hit.
- **`snap`** takes any position to a stop: `Before` to the nearest one at or before it, `After` to the nearest one at or after it, and to the only one left at the ends of the text. `caret`, `step` and `beside` do this themselves. The view never changes a selection.
- `Step` is `Left`, `Right` (as seen on screen), `Previous`, `Next` (in the text), `Up { x }`, `Down { x }`, `LineStart`, `LineEnd`. Movement by words is the editor's, over the displayed text, with `passage`.
- **`passage` gives the displayed text around a place up to where it ends hard:** a line, or a paragraph that flows, however many rows it has. A `<br>` in a cell and a hard break end one too. An empty line has an empty text. So the rule of what a word is stands in one place, the editor. The text is that of the layout, lent and not copied, and nothing of it is kept.
  - **What counts as what.** U+FFFC stands for a formula, an image on screen, a diagram and the box of a task, one for each. The source can have that character too; `beside` says which it is. An entity, the number of a footnote, a tab, and the text in place of an image are the characters that they show. The last one stands between U+2068 and U+2069. What hangs before a line shown as source (`- `, `> `) is part of its text.
  - **`places` is the way back:** the stops around a part of the text, the first as `After` and the second as `Before`. So hidden syntax beside the part is outside. An end inside of a replacement or a grapheme goes on to its end. At the ends of the text there is one side only, so an empty part there gives one place twice. `Next` from the end leads into the text after it and `Previous` from the start into the one before it, further on in the source each time. Only at the ends of the document it stays. Every range has an answer: it is cut to the text, and a reversed one is empty at its start.
  - **The object of a U+FFFC,** or of the text in place of an image, is `beside` the second place around that U+FFFC or around the closing U+2069, on the side `Before`. If there is none, the character is one of the source. A diagram shown as its source is text with places in it, so `beside` has no object there.
- **`Left` and `Right` cross what stands there on screen,** also where the direction changes. At the end of a row they cross the next character of the text, since both rows meet in one stop. Where a text ends on screen, they go on to the text below or above it, by its direction.
- **`Up` in the first line goes to its start, `Down` in the last one to its end.** At the ends of the text every step stays where it is.
- **A replacement that is longer than a row** is cut like a word, and has its stops in the first and the last of its rows. `Up` and `Down` pass over a row without a stop.

**Objects and links.** `Hit` answers two questions. `object` is what lies there in place of text: `range` is its source, with its delimiters. `link` is what a gesture there would open: the innermost link at the point, whether Markdown or a formula made it (`\href`, `\url`).

- **Links inside a formula** come with their target, class and rectangle, also in the companion preview. `\href{a.md}{x}+\href{b.md}{y}` has two. Their `range` is that of the formula, since RaTeX does not say where a part of a formula stands in its source.
- **A link that runs over several lines** is listed by `links` once for each, with its rectangle there, and more often in a line where the direction changes inside of it. The order is that of the text, an inner link before the one around it. The one in a `Hit` has the rectangle at the point.
- **One policy for all links** (ADR 0022 §5): the crate classifies, the host acts. Whether a relative target lies inside the repository is for the host to find out, on the object that it opens.
- **A plain click edits, a gesture opens.** A plain click moves the caret to `hit.at`, for a formula its nearer edge, and that reveals the source (D66). The explicit gesture opens `hit.link` and moves no caret, so nothing is revealed. Which gesture it is, the platform decides; in `Preview` and in a read-only view it can be the plain click. A formula shown as source has no link to hit but the one in its companion.
- **D66, Backspace:** `beside(caret, Before)` says whether a formula ends there. The editor then moves the caret to its range, which reveals the source. No key deletes a formula whole.

### Pages

Paper, margins, columns, gap and zoom are settings. Columns, zoom and scrolling arrange the pages and never break them again.

- **`page(n)`** is a page's source range and its rectangle in the viewport's coordinates, which can lie outside of it. `exact` says whether any break before its end can still change. It comes from the table of breaks and needs no layout. `NoSuchPlace` comes only when the count is exact; before that, the answer for a page beyond the known breaks is `NotBroken`.
- **`paint_page(n)`** paints one page in its own coordinates, from its upper left corner, without zoom, columns or viewport.
- **Exact breaks** need the layout of every block and the size of every image before them. One loop finds them, for a jump and for an export. A pane makes one round in a frame; an export waits where nothing remains and images are `Loading`:

  ```text
  r = view.update(&d, …)
  while not r.scroll.pages.exact
      p = view.advance(&d, …, 64)
      for each of p.wanted: set_external(id, Loading), load it, and then Ready, Failed or Blocked
      r = view.update(&d, …, {scroll: Keep})
  ```

- **Export** needs no mode of its own: a `Document` with the frozen text and a `View` with `Preview` and `Pages`, both only for this. Nobody edits that document, so its revision cannot change on the way. Its images have entries of their own, since it is another document. A web image that somebody has loaded in a pane begins as `Blocked` here too; the host finds both by their target and gives the size, or leaves the address on the page. After the loop, for each page: `paint_page(n)`, and where that is `NotLaidOut(need)`, `prepare` and once more. A writer for PDF reads the `DisplayList`.

### Painting

`DisplayList` is one batch of flat arrays: glyph runs, glyphs, rectangles, paths, external rectangles, and the order to paint them. The caller keeps the value and its memory from frame to frame. It has two layers, **backgrounds** and **content**: the host paints the first, then its own selections and marks from `rects`, then the second, then the caret. Colours are already resolved from the palette. An external rectangle carries its `ExternalId`.

**Clips (D139).** In `Pages` the ink of one sheet never reaches another sheet or the gap between them. The list says so by itself: `Draw::Clip(i)` stands in the order of the content, before what belongs to a sheet. The background has none today: its rectangles end at the edge of their sheet, also where a letter is wider than the paper. Every painter, the host's own too, does this:

- Each layer begins with the viewport as its clip.
- `Draw::Clip(i)` paints nothing. From there on, everything of this layer goes only inside of `rectangles()[i].rect` and the viewport, up to the next `Clip`, which replaces it.
- That holds for the host's pixels of a `Draw::External` too. A host that paints these apart from the order takes the last `Clip` before each.

What the host adds between the layers needs no clip, since `rects` are inside of their sheet, like every rectangle of a line, a link or a caret. A float stands over all sheets, after a `Clip` with the whole viewport. A list of `Scroll` or of `paint_page` has none.

`raster::draw(&DisplayList, &mut Resources, Target)` paints a layer with tiny-skia into the host's `&mut [u8]`. A host with its own painter reads the arrays instead.

### A line outside of a document

```rust
impl Label {                                                             // Clone, Send
    pub fn new(text: &str, font: &Type, width: Length, res: &mut Resources)
        -> Result<Self, DocumentError>;
    pub fn natural_width(&self) -> f32;       // if nothing were cut
    pub fn width(&self) -> f32;               // never more than was asked
    pub fn baseline(&self) -> f32;            // down from the upper edge of the line
    pub fn height(&self) -> f32;              // the line of its Type
    pub fn is_cut(&self) -> bool;
}
pub fn raster::label(label: &Label, at: Point, color: Color, res: &mut Resources, target: Target<'_>) -> Result<(), raster::Error>;
```

A `Label` is a name in a tree, a title or the text of a button: one text in one type on one line. It is set like a paragraph of a document, by the same code: faces, order of characters, tabs, boxes for what no font has, baseline.

- **What is wider than asked is cut** between two clusters and ends with `…`. So a ligature or a letter with its marks is there or not. The ellipsis stands where the text goes on: at the right, or at the left in a text from right to left. If it has no room either, nothing is drawn, the width is 0, and `is_cut` says so.
- **Blanks at the end are left away.** One with a mark shows something, so it counts. Laid out in its natural width, a label is whole. A long text can be wider than any `Length` (65,536).
- **A line break is shown as `↩`,** `\r\n` as one. It never makes a second line. `…` and `↩` are both in the built-in fonts, so they are there whatever the host has. The sign stays a grapheme of its own, as the line break was: no emoji or mark beside it takes it in.
- **A text of 4 GiB is refused** with `DocumentError::TooLong`, like a document. The signs for the line breaks count, and nothing is allocated before.
- **`at` is the upper left corner of the line.** Where a label stands in a wider space, also one from right to left, is for the host to say.
- **The colour comes with the drawing,** so a chosen row is not laid out again. The scale is that of the target, as for a document. Both painters refuse one over 2¹⁰⁰: a letter could have places there that are no numbers, and nothing would be drawn. The target's layer has no meaning for a label.
- **Only the surface clips it.** A letter with many marks can reach the line above, as in a document. What lies over a label is drawn after it.
- **The host keeps the labels it shows.** There is no store of them. Drawing one again lays nothing out. `new` takes O(n) for n bytes, also if little of them is shown, since it measures all.

### Fonts

`Resources::new(fonts, limits)`. A font is `Arc<dyn AsRef<[u8]> + Send + Sync>` with a face index, so a host can hand over a mapped file: a system CJK font of 100 MB must not be copied to the heap. The order of the list is the order of fallback. A face with unusable metrics is refused by index; the spike met one with infinite advances. The fonts of formulas are built in.

### Edit lists

R7's commands return a `Plan` with the `DocumentId` and the `TextRevision` it was computed for, the smallest replacements in the form that `Document::edit` takes, and what was left alone and why. `Plan::edits(&doc)` gives them out only for that document at that revision, and `Stale` otherwise. A plan is not carried over to a later text: whether it is still right depends on what changed. The editor asks again. The crate never applies a plan; the editor sends it like any other edit.

### Sequences

Each shows calls that went wrong in an earlier version. `…` stands for arguments that do not matter.

**B1, two documents at one revision, and an old position.**

```text
a = Document::new("alpha", 7);  b = Document::new("beta", 7)
view = View::new(&a);  s7 = view.update(&a, …, {revision: 7}).stamp
view.update(&b, …, {revision: 7})   → Err(Stale(Document))     before: accepted, a's kept layout for b's text
view.layout(&b, &s7)                → Err(Document)
p = view.layout(&a, &s7).hit(point).at
a.edit(7, 8, …)
view.layout(&a, &s7)                → Err(Revision{have: 8})
s8 = view.update(&a, …, {revision: 8}).stamp
view.layout(&a, &s7)                → Err(Revision{have: 8})   before: p was taken for a place of text 8
view.layout(&a, &s8).caret(a.map(7, p))                        p where its neighbour is now
view.update(&a, …, {revision: 7})   → Err(Stale(Revision{have: 8}))
right = View::new(&a);  right.layout(&a, &s8) → Err(View)      a point of the left pane
right.advance(&a, …)                → Err(NoLayout)
view.follow(&a);  view.layout(&a, &s8) → Err(NoLayout)         before: Generation, and no stamp to take
```

**B2, one more `a` in a row of them.** The text is 100 times `a`, the first visible line begins at 50, and no caret is on screen.

```text
left.update(&d, …, {revision: 1});  right.update(&d, …, {revision: 1})
d.edit(1, 2, [0..0 "a"])            d.edit(1, 2, [100..100 "a"])       the same text and the same block
d.map(1, {50, After}) = 51          d.map(1, {50, After}) = 50         before: no way to tell
left.update(&d, …, {revision: 2})   → anchor: Kept
d.edit(2, 3, …) … d.edit(9, 10, …)
right.update(&d, …, {revision: 10}) → anchor: Kept                     from 1; left's update took nothing away
10,000 edits later:  right.update   → anchor: Reset                    said, not guessed
```

**B3, a drag that begins in a table** shown whole, with its companion, and an image that arrives.

```text
update({pointer_down: false, selections: [caret in the last cell]})   source and companion
update({pointer_down: true,  selections: [caret]})                    held from here
update({pointer_down: true,  selections: [cell .. next paragraph]})   the same lines at the same places
                                                                      before: the companion went, the text jumped up
res.set_external(image, Ready{size});  update({pointer_down: true, …})   the same; before: the image pushed the text
update({pointer_down: false, …})    the companion goes, the image has its size, the whole table is source,
                                    all in one update, around the line of the head
```

The table is source without a preview after the release because the selection has left the cell. Before, the rule counted the cells it touched, and that was one. A drag that stays inside of the cell keeps the companion, also after the release.

**B4, a formula in a table shown whole.**

```text
settings.table = Whole;  update({selections: [caret inside of $x^2$ in a cell]})
layout.companion() → the table, below its source, with space of its own
layout.float()     → x², below the line of the formula, without          before: at most one of them
```

With `Cell`, only the float is there. A selection of the `x` alone changes nothing. With one from the formula to the text beside it, in the same cell, the companion stays and the float goes.

**A caret between the cells** of `| a |`, `|---|`, `| 1 |`, shown whole.

```text
caret in a      → companion
Down, to |---|  → companion                                            before: none, and the text below jumped up
Down, to 1      → companion                                            and down again
from a to 1, selected → source without a companion                     D84
a `-` of |---|, selected → the same                                    it is inside of no cell
```

**B5, `x&fjlig;y`,** displayed as `xfjy`; the reference takes the bytes 1 to 8.

```text
step({1, After}, Next)              → {8, Before}                      before: a stop inside, without an offset
hit(between f and j)                → {1, After} or {8, Before}, the nearer one
snap({4, Before}) → {1, …}          snap({4, After}) → {8, …}
caret({4, After})                   → the place of 8; no error
rects(4..5)                         → the rectangle of fj
```

**B6, Backspace after a jump.** The caret goes behind a formula in a block that is far away.

```text
layout.beside(p, Before)            → Err(NotLaidOut(need))            before: None, and Backspace deleted a `$`
view.prepare(&d, …, &need)
view.layout(&d, &s).beside(p, Before) → Ok(Some(Object{range: 900..907, kind: Formula}))
view.layout(&d, &s).beside(q, Before) → Ok(None)                       nothing there, and known
```

**B7, pages.** In two columns, three pages and four pages have the same height.

```text
update({flow: Pages{columns: 2, …}, scroll: Page(40)})
   → pages {count: 45, exact: false}, jump {40, Pending}               by estimates
the loop under "Pages", images included
   → pages {count: 43, exact: true}, jump {40, Arrived}                page 40 at the top all the time
layout.page(40) → {range, rect, exact: true};  layout.page(43) → Err(NoSuchPlace)
update({scroll: Page(60)})  → jump {60, NoSuchPage}, the last page
update({scroll: By(30, 0)})                                            panning; before: two owners of the position
```

**The next line in the next column.** Pages of 600 with a gap of 40 and margins of 50. The caret is in the last line of page 0.

```text
c = layout.caret(p)                 → rect at 350, x: 300
layout.step(p, Down{x: c.x})        → the place 300 into the text of page 1, at 990 on screen
                                                                       before: 350 lies left of page 1, so its line start
update({scroll: By(30, 0)});  the same step → the same place           before: 30 beside it
```

**B8, two links in a formula.**

```text
hit(on the x of $\href{a.md}{x}+\href{b.md}{y}$)
   → object: Formula, link: {class: Relative, target: "a.md", rect}    before: the target was lost in the layout
hit(on the +)  → object: Formula, link: None
plain click    → the caret at hit.at, the source is revealed
gesture        → the host checks and opens a.md; the caret stays
```

**An equation in front of others,** in a document whose second block is `$\eqref{b}$` and whose 200 equations follow, `b` being the label of the last.

```text
r = update(…)                       → unread: 136, remaining: …        64 are read; the reference is empty, not wrong
p = advance(&d, …, 200)             → unread: 0                        the same stamp, so still the same picture
r = update({scroll: Keep})          → unread: 0                        (200)
d.edit(1, 2, [0..0 one more])       at the top, with a label `b`
r = update({revision: 2})           → unread: 0                        one formula is read
   the reference is (1): the first label counts. The last equation is (201) and has the error mark
   the numbers on screen are new; the blocks below count in remaining, since their heights are estimates now
```

**Image B in the place of image A,** while A is loading, in two panes.

```text
left.update  → wanted: [A];  set_external(A, Loading);  right.update → wanted: []
d.edit(… a.png → b.png …);  left.update → wanted: [B]
set_external(A, Ready{…})           the entry of A; nothing on screen moves
an image by https: never in wanted; Blocked, with a load action; on the gesture
                                    hit(point).object → Image(C);  set_external(C, Loading)
```

### Limits that are known

- **A frame costs what its blocks cost, each whole.** Finding the logical window takes O(visible blocks + log of all blocks). A block visible in part is laid out entirely. A paragraph of 100,000 characters is one block. A key in it reads and lays out all of it, source line by source line ("R3: layout"). Whether the layouts of its other lines should be kept is decided at 6a's measurement (D68). Beyond the blocks on screen, an `update` reads at most 64 formulas for equation numbers. Drawing also paints the formulas with a smash of the blocks up to one screen around (R4).
- **A key copies the text once inside this crate** and parses all of it: O(length), no matter how small the edit. No text crosses the boundary for it.
- **Showing newer source while a parse or a formula is late** (D66) is *not offered,* and no such delay is reported. `edit` returns when the blocks are there, and `update` when every formula on screen is read and laid out; until then the old text is on screen. `Document` does not know `View` or `Resources`, so a host can run `edit` on another thread, but it cannot show the new text meanwhile.
- **An edited diagram outside of its companion** has the size of a placeholder until its new picture is there, so the text below moves twice. This is what the other pane of split mode shows. Only the companion keeps the last picture.
- **A link in a formula whose box is empty** has no rectangle, such as `\href{u}{\smash{x}}` and `\href{u}{\mathllap{x}}`: the sign is drawn and links to nothing. RaTeX's display list does not say which signs lie in which rectangle, so the ink cannot stand in for the box without a pass of its own.
- **A long `\tag` names nothing:** one of more than 1,024 nodes, or nested deeper than 32. The references of one formula put in 16,384 nodes together, and the others are red. Otherwise one formula with the 1,000 references that RaTeX allows could take hundreds of megabytes.
- **The view keeps what every formula says,** outside of `Limits::formulas`: about a hundred bytes for each, and beside that the content of each `\tag` with a label as nodes, some hundred bytes for each sign of it. Only a text of long tags with labels makes this large.
- **A label between a sign and its exponent,** as in `x\label{a}^2`, sets the exponent beside an empty group. The place is slightly another one.
- **Glyph measurements from the host** (ADR 0026, "One layout") are *not offered.*

Newer source and glyph measurements are promises of accepted decisions. D127 has put them off: the first waits for 6a's measurement (it reads D66 so), the second for a host that needs it (it reads ADR 0026 so).

### Open: composition

The composition interface is **not** frozen (D68, D112): it waits for the input probes. Provisionally:

- `Composition { replaces: Range<usize>, text: &str, selection: Option<Range<usize>> }`. The text is laid out in place of `replaces` and never enters `Document`. An empty text is a composition too; it does not mean "cancelled".
- Its line is shown as source, and the float is hidden (D84).
- A place inside the uncommitted text is not an offset of the source, so it has its own address: `Place::Source(Pos)` or `Place::Composition(usize)`. `caret` takes both, so that a candidate window can be placed. `hit` would then have to return both, so `Hit::at` is a `Pos` only until this is settled.

Outside of this section three names depend on it: `Place` in `caret`, `Hit::at` and `Input::composition`.

### Reserved, not built

- **Damaged regions** for repainting only what changed.
- **Formulas in a line outside of a document,** for titles in the file tree and the outline. `Label` shows their source.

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

**Task markers without body text (R7 follow-up).** A list marker can be
on a line of its own before the brackets. comrak 1.4.0 removes a paragraph
that contains just a task box. It counts EOF as a separator too. R1 puts
back that paragraph on the line of the brackets. A space, tab, CR, LF
or CRLF after them gives a task box. At EOF, ADR 0022 §4 gives ordinary
bracket text inside the list item. The container and the task mark are
decided together, so the displayed object and the syntax command agree.

**The mapping is checked, not trusted.** The displayed text of every text node, code span, formula and code block is rebuilt from the source and compared with what comrak says. If a block fails, it is shown as source and counted. The tests require the count to be zero on all their inputs.

### Where the product differs from comrak

| Rule (ADR 0022 §4) | comrak 1.4.0 | The adapter |
|---|---|---|
| Unicode whitespace next to a `$` | Tests ASCII only | Below |
| Alerts at top level, the first line is the marker alone | Accepts nesting and a title | Its extension is off; the adapter reads the first line of a top-level quote |
| An autolink starts after whitespace, `*`, `_`, `~`, `(` or a line start | Does not check it for `http://` | The link becomes text again |
| Front matter | Allows trailing blanks | Recognised here |
| The first word of a fence's info is exactly `math` | Leaves it to the reader | Read here |
| A comment ends at the first `-->`, data at the first `]]>`, an instruction at the first `?>` (CommonMark 0.31.2, §6.6) | Steps over the end if one more sign of its kind stands before it: `--->`, `]]]>`, `??>` | Below |

**Where comrak is overruled, the crate reads the block itself.** comrak cannot be told of the first, the third and the last rule, and after a `$…$` or a link that the dialect refuses, the rest of the paragraph reads differently: in ``$`` U+00A0 `x$y$`, the formula is `y`. comrak reads from left to right, and with the first two of these rules it only accepts too much. So a block whose tree holds no refused construct has neither fault. A missed end does not show in the tree: `foo <!-- a ---> bar <!-- b -->` is one comment to comrak, and `bar` was hidden. It shows in the text, so a block that holds one of the three strings anywhere counts as well. In every other block comrak's reading stands. A block or cell of either kind is read by `reader.rs`, once, from left to right, with the three rules in place. Its labels, targets and formulas come from the text itself.

- **What it is.** The algorithm of the CommonMark appendix with the limits and choices of comrak 1.4.0, from which it is ported (BSD-2-Clause, `licenses/LICENSE-comrak`), for the constructs of the dialect. About 1,250 lines, with `scan.rs` for the tokens and `content.rs` for the lines of a block without their prefixes.
- **Why it can be trusted.** It has a second set of rules, for tests only: comrak's own. With these it must read *every* paragraph as comrak does, but for texts with one of the three strings, where comrak is no oracle; there a direct search for the first end is. And with the dialect's rules, used for every paragraph, it must agree with the product, which uses it only where comrak is overruled; this shows that no refused construct is missed. Both hold on all short texts over seven alphabets and on random ones ("Tests of R1").
- **Differences that stay, since nobody sees them.** Data, declarations and instructions are shown as their source, as what is no HTML is. So it does not matter that comrak takes `<![cdata[` for data, asks for a blank after the name of a declaration, and looks for no `<!` behind a comment without an end.
- **In doubt it is used.** A footnote reference with a `$` in its label is read again, because comrak drops what it read inside. This costs time only, since the two agree.
- **One difference that stays.** Both readers may expand references to as many bytes as the document has (100,000 at least), each on its own account. In a document that uses them up, a block read here can show a link that comrak would not have expanded any more. The total is bounded by twice the allowance.

Ways that were tried or considered, and why not:

| Way | Why not |
|---|---|
| Show comrak a copy in which the refused byte is another one, and parse again (the first version) | The other byte leaks: into labels (a false link), into TeX, into targets that then have to be found again. A chain of refused constructs needs as many parses as it is long |
| The same with whitespace of the same length | It leaks in the same places, and moves the ends of bare targets, `<…>`, attributes, hard breaks and closing `#` |
| Read one paragraph again with placeholders for all refused `$` | A placeholder breaks tokens that may hold a `$`, and which `$` are refused is known only as one reads |
| A patch to comrak (about 10 lines, and three patterns) | A fork to maintain for three conditions. It could be offered upstream, and would then make `reader.rs` unnecessary |
| This reader for every paragraph | Less code in the product, since the undoing and the realignment of comrak's inlines go. A fault in it would then reach every text and not a few. Possible later |

**A limit of the rule itself:** `mailto:a@b.c` and `xmpp:a@b.c` stay text, because a `:` stands before the address (ADR 0022 §4, example 602's rule). The specification at tag 0.29.0.gfm.13 has no such example.

**An alert is read as GitHub reads it,** from the finished paragraph: the first line of the first paragraph of a top-level quote is the marker, blanks after it aside. So `> [!NOTE]` followed by an indented line gives a paragraph, not code.

### Incremental, and equal to fresh

New spans are written to one reused buffer and compared with the old block found at the same place through the edits. Equal means equal in every field; there is no hash. An equal block keeps its memory and its identity, and a view keeps its layout.

| Per edit, for `n` bytes, `B` blocks, `S` spans | Time | Memory allocated |
|---|---|---|
| New text, line starts | O(n) | the new text; the line table only grows |
| Mapping of the edits (`Document::map`) | O(edits) | the last 8,192 changes and replacements: at most 8,192 places in each of two lists, 229 KB together. A larger change takes 12 bytes for each replacement, until the next change |
| Parse | O(n), one pass | comrak's arena, freed at the end |
| Blocks where the dialect overrules comrak | O(their bytes + m log m) for m marks; the definitions are collected once if there is such a block | their content without prefixes, their tokens and marks, the definitions |
| Extract and compare | O(n + S + B), times the depth of the containers | none, once the buffers have grown |
| A changed block | O(its size) | one box and at most five lists |

**Invariant:** after any sequence of edits, the blocks equal those of a new document with the same text.

`reset` compares the old and the new text from both ends. What lies between the first difference and the last counts as one replacement, for the blocks as well as for the mapping.

### Tests of R1

- **Conformance** (ADR 0022 §4), `source/tests/conformance.rs`. The base configuration gives the specification's HTML for all 652 examples. For the product configuration, a writer that exists only in the tests makes HTML from *our* blocks, spans and marks, not from comrak's tree: 646 examples give the official HTML and 6 their fixed expectation. So the counts test what the product uses. Example 12 is one paragraph of escaped characters, in which only `\[\\\]` is a formula; its fixed expectation has the rest as well.
- **The dialect,** `source/tests/dialect.rs`: all 23 GFM examples of tables, task items, strikethrough and extended autolinks, copied from the specification; front matter; alerts; footnotes; comments and `<br>`; every delimiter of a formula. Every case that overrules comrak also shows that comrak alone gets it wrong. The findings B9 to B12 of the review of `ecb8b36c9` have their cases here; all of them fail on that commit (2026-12-25).
- **The ends of comments,** in the same file: on all texts of up to five pieces, in five kinds of blocks, what is hidden is what a direct search for the first `-->` finds. Data and instructions with one more sign before the end have their cases, and a byte order mark has no width.
- **`$` against a small reference scanner** written from the text of the ADR: all 55,987 strings of up to six letters over `$`, `a`, `1`, space, U+00A0 and `\`.
- **The reader against comrak, both ways,** `source/tests/readers.rs`: by comrak's rules it gives comrak's blocks, and the product gives what the reader gives for every block. On all texts of up to 4 or 5 letters over five alphabets of delimiters and one of addresses, and on random paragraphs in 15 kinds of containers with 7 kinds of ends, lazy lines and tabs included. A test shows that the random texts hold every construct. Beyond the suite's 30,000 cases of each of the four random properties, 1,500,000 of each ran once on 2026-12-25 before the scanners were rewritten to count their steps, and 300,000 of each on the code as it is. `heavy_readers_agree` subsequently passed at `39e691bb9` with 3,000,000 cases for each property.
- **Linear work:** for 10,000 random texts "beginning, piece repeated, middle, second piece repeated, end", the bytes looked at grow by at most the factor of the length, between 100 and 400 repetitions. What is asked of comrak for a new entity or character is not in that count; it is about 40 bytes each time.
- **The mapping of positions,** `changes.rs`: against a model in which every character has a number, over several steps, for both affinities; and the order of places is kept.
- **Properties,** `source/tests/properties.rs`, over random documents made of 84 difficult pieces, with fixed seeds: the spans partition the bytes and no block falls back to its source; where the adapter does not overrule comrak, our HTML equals comrak's; after every edit the blocks equal those of a new document, and a kept identity means the same source and the same block. A heavy run (`--ignored`, in release) has a hundred times the cases. The way between the source and the displayed text is tested with R3 (`tests/shown.rs`).
- **Counts,** `source/tests/counts.rs`: one key in 1,000 paragraphs builds 1 block, compares 1,999 and reads none again. Changing a definition builds the blocks that use it. 24 hostile texts of up to 240,000 characters are read.
- **Negative controls:** the partition check and the comparison are each shown to reject a wrong input. In addition, 13 defects were planted by hand one at a time on 2026-12-24 (a rule left out, a stale block kept, a line counted wrongly). The tests caught 12. The thirteenth showed that a rule was not needed, and it was removed. The next heavy run then found a fault in the code that the rule had hidden: an address that ends in `>`. It is fixed and has its own case.
- **Negative controls of the reader, the mapping and the lengths:** 32 defects were planted by a script one at a time on 2026-12-25. The tests caught 30. The other two were a nested bracket that no longer rules out a label, which costs time and changes no result, and a scan that does not count its steps. The linear test now also nests its pieces and counts looked-up labels, every scanner has a test of its count, and both defects are caught.
- **Negative controls of the repairs after the second review:** 14 defects were planted by a script one at a time on 2026-12-25, among them comrak's own three patterns, and the tests catch all 14. One passed at first, a log of changes that keeps one replacement too many; it has a case now.

**Loose task lists, 2026-12-25.** `heavy_as_comrak` reduced a mismatch
to `- [ ] \n\n- [ ] `. The reader keeps a paragraph for laying out a lone
task box. The HTML writer in the tests already wrote the box with its
list item but added `<p></p>` in a loose list. Two new tests failed.
The writer now skips that paragraph only when the box is its sole mark
and a single hidden span covers the source. An empty link still has a
mark of its own and keeps its paragraph. The cases include nested and
quoted lists, both cases of `x`, a bullet on its own line, a following
paragraph and literal brackets at EOF.

On macOS arm64, all 51 ordinary `source::tests` passed, including the
conformance counts above. The release rerun of `heavy_as_comrak` passed
with the same seed, 2,000,000 generated cases and the same exclusions.
The 412 ordinary crate tests, formatting, host clippy and the Linux-target
clippy passed. At `39e691bb9`, the same generator passed on Linux arm64.
The release run of all 13 heavy checks on that platform passed in 848.45 s
with four test threads and `MALLOC_ARENA_MAX=2`. Its container recorded
`memory.peak` of 43,081,728 bytes under a 512,000,000-byte cap, zero swap
and no OOM. The two ignored tools that write a table and draw sample
pictures were outside the selection.

## R2: math

`Engine` in `src/math/` turns a formula into glyphs, lines and outlines in em, with its own box, and keeps the results. The text of a formula comes from R1: every delimiter of D21, without the prefixes of quotes and lists.

| File | What it does |
|---|---|
| `macros.rs` | Commands and environments that RaTeX lacks or reads wrongly, on its macro table. Nothing is put before the text, so the places in an error stay those of the source |
| `tree.rs` | Corrects what RaTeX accepts and would draw wrongly, between its parser and its layout |
| `recover.rs`, `structure.rs` | Reads a formula with errors (D84) |
| `formula.rs` | From RaTeX's display list to ours: colours as roles, equation numbers apart, glyphs of the host's fonts, a box for a missing one |
| `../cache.rs` | Results by definitions, source, style and equation number, with a budget in bytes. The one used longest ago goes first. Ported from StickyMD (MIT, `licenses/LICENSE-StickyMD`) |
| `../target.rs` | The class of a target by ADR 0022 §5, for the links of Markdown and of math |

The rest is written for this crate. One function, the walk over RaTeX's tree in `tree.rs`, follows RaTeX's own (MIT, `licenses/LICENSE-RaTeX`).

### Reading a formula with errors

A formula is read as it stands. If RaTeX reports an error, a copy is repaired and read again:

1. At once: what is open is closed at the end of its cell or of the text, `\left` and `\right` without a delimiter get an empty one, and a half-typed `\begin{…` or a stray `}` becomes red.
2. For each error after that: an unknown command draws its own name in red, together with all other unknown ones; a missing argument is empty; what still cannot be read is its source in red.
3. The mark stays, the source is never changed, and what draws nothing but red is shown as source by the host.

**Bound:** 16 readings of one formula. **Termination:** each repair either adds an insertion, at most three at one place, or gives up a stretch of the source, and nothing is repaired inside of what was given up. RaTeX's own limits end a formula whose macros expand without end, and that is not tried again.

**Copies during expansion (2026-12-25).** A limit on calls alone did not bound the cost of duplicating arguments in our own handlers. During `many_random_formulas_do_no_harm` macOS recorded a peak physical footprint of 161.2 GiB for the whole test process. A stack sample during the growth showed `sideset` transferring an argument. The run was stopped. The same test alone failed allocation on Linux arm64 with a 512,000,000-byte cgroup, no swap and a 408,000 KiB address-space limit. The expander test `repeated_arguments_spend_the_parsers_copy_budget` then showed that a series of short calls could make more than 100,000 uncharged copies of tokens.

The handlers for `\sideset` and ordered `\dv` and `\pdv` now move each argument once into a text macro. RaTeX 0.1.16 (`macro_expander/template.rs`) counts the literal output and each extra use of a parameter before cloning any tokens. Its cumulative limits for this path are 100,000 tokens and 8 MiB of token text per parse. They do not bound the whole heap. Running the same heavy test in the same Linux limits passed, including the four streams of 100,000 random formulas and 400 rounds over the damaged corpus. A repeat in a fresh cgroup with the same binary recorded 61,448,192 bytes at `memory.peak` and no swap or OOM events. The macOS and Linux counters measure different things. The normal formula corpus and command snapshots still match.

**The default of an optional argument (2026-12-26)** was the same fault once more: the handler of `\deve@optional` copied it at every call. A formula of 33 KB with a default of 30,000 letters and 900 calls took seconds. Now the replacement of the command holds the default behind `\deve@optional`, so RaTeX counts each copy before it is made, as for any macro, and the handler moves it. `a_default_spends_the_parsers_copy_budget_at_each_call` failed before, also for a body that has no use for the argument.

- **A call is three of the 1,000 expansions** that RaTeX allows in one formula. A first form of this repair took four, so 251 calls were too many. The definition is one too, so 333 calls work and the 334th gives an error. Both are tested.
- **The body has a name with a blank in it,** which no formula can write. Before, it was `\foo@body`. RaTeX takes `@` into a name, so a formula that defined `\foo@body` itself changed `\foo`.

**Work that RaTeX does not count (2026-12-26).** Two handlers did more than their arguments are long:

- `\providecommand` wrote out the old definition to compare it with what an unknown command draws. 900 times a definition of 30,000 letters were 27 MB. It now compares token by token and stops at the first difference.
- `*{n}{…}` in the columns of an array repeated up to 256 tokens of any length: 10 MB for a command of 40,000 letters. Now each 32 bytes of a token count as one.

What the others do beside RaTeX's count grows with what they read. They move their arguments, and may write a sign as a few tokens. `\begin` and `\end` also copy the names of the open environments, and look ahead to the end of theirs. An end that comes out of a macro is not seen, so each of many environments could read all that is left. What a formula reads ahead in total is therefore limited to 262,144 tokens, four times its longest text; beyond that it is an error like those of RaTeX's own limits. What a handler notes in the macro table has a name with a blank, which no formula can write.

Twelve planted defects are caught, one of them only since a case was added: an empty column, repeated without a limit.

**A place in an error is one in the source, or none.** `recover.rs` reads it in one function, and nothing else takes an offset out of an error of RaTeX. What a macro of this crate makes from a text of its own stands at 0, before everything that has a place; the body of a macro of RaTeX is shorter than the 4,096 blanks before the source. As a second guard, a place inside of a character is no place, so a wrong one costs a worse repair and never a panic.

**No silent mistakes.** `\sqrt&` and `\frac{a}\\` are errors in TeX, but RaTeX takes the end of the cell as the argument; the tree is checked for it. The two ends of an environment are compared as they were written, since `cases*` is drawn as `cases` and RaTeX would take one for the other. A number of columns in `*{…}` that is none, or too large, is an error. So is a second `\tag` for one formula, and a size of a `\DeclarePairedDelimiter` that is not one command. `\cr` ends a row as `\\` does, and `%` in the address of a link is an ordinary character. The rows of an environment are numbered here and not by RaTeX, which also counts those with a `\tag`: LaTeX gives (1), (T), (2). Whatever ends up red carries the error mark. Six characters that RaTeX has metrics for are missing from its fonts and go to the host. A character that no font has is a visible box and an error.

| Per formula of `n` bytes | Readings | Layouts | Time beside RaTeX's own | Memory |
|---|---|---|---|---|
| Stored | 0 | 0 | one hash of the source, O(n), and O(1) | none |
| Correct | 1 | 1, or 2 if it needs the host's fonts | O(n + nodes of the tree) | the result, counted against the budget |
| With errors | at most 16 | the same | O(n · log n) for each reading, with the levels of nesting as a factor, at most 64 | the same, and a repaired copy of the source for each reading |

`Work::looks` counts the units and repairs that are looked at. A test asks for at most 4 for each reading and byte in 15 kinds of repeated text, at 200 and at 800 repetitions, and for at most 8 in 400 random ones. The first version went through all units at the end of every cell: 503,004 looks for 500 cells and 8,012,004 for 2,000 (B17).

The store finds, adds and drops one entry in O(log entries). That follows from its ordered map, as the cost of `Document::map` follows from its one walk; no test counts these two. The host is asked for the size of a character once for each layout, however often it stands there.

**Definitions** are known by their place in memory, so they mean the same to every engine. An engine holds the last eight texts, and the formulas of an older one go with it. A text is used only if a command that stands behind it still draws its `x`, exactly and without a mark. RaTeX's `\let` and `\noexpand` take the end of the text without an error, so `\let\a=` alone looked right and then took the first sign of every formula. Of this crate's own functions, only the one that goes through the rows of an environment (`cells`) reads to the end of the text without an error, and it puts back all that it read; the others report what is missing.

**`\providecommand` defines what LaTeX lacks.** A name counts as defined if the document defined it, or if LaTeX has it with the packages that `scripts/latex-lacks.py` names. `esint` is not one of them, since it changes the integrals of the others; so `\fint`, `\oiint` and `\oiiint` do not count. RaTeX and the table of this crate have 159 names that LaTeX lacks, such as `\R` and those of `physics`. They stand in one list, `LATEX_LACKS`, and do not count, so the user's own definition wins. `scripts/latex-lacks.py` asks LaTeX for them; a test asks that each is a command here and is replaced.

A source over 64 KiB is shown as source, and definitions over 64 KiB are not used.

**Links in formulas.** `\href` and `\url` keep their target, its class and a rectangle in the coordinates of the formula. RaTeX drops the target and draws the content blue. Here the content is in the ink of links, the target is out of the picture, and the rectangle travels through the layout as a background in a reserved colour, so it is moved and scaled with what it surrounds. A colour that a writer chooses cannot be one of the reserved ones.

**Bold is bold.** Where no bold font exists, and for `\pmb`, a sign is drawn three times, a little apart, by the distances of amsbsy. RaTeX has a node for this, but draws its copies at one and the same place, so nothing was thicker; the comparison by eye had missed it, and a test of the place of a link found it (2026-12-25). An outer `\boldsymbol` or `\pmb` leaves a bold sign as it is; before, each level of `\boldsymbol` multiplied the items by four.

### LaTeX is the reference (D87)

The corpus is the 115 formulas of [the coverage study](../research/2026-12-21-math-coverage/corpus.txt), and beside it 88 short formulas, one or more for each command that this crate adds or corrects. The tables `src/math/tests/corpus.txt` and `commands.txt` record for each the state, the size of its box, what is drawn, and the size that LaTeX gives. Any change fails a test.

| State | Corpus | Meaning |
|---|---|---|
| `Clean` | 109 | Drawn, no mark |
| `Marked` | 5 | Drawn in part, or only near to LaTeX, with the error mark |
| `Failed` | 1 | The source is shown |

- **Marked:** 034 (a lone `\eqref` shows its unresolved key since `20ba860b5`), 041 `@{…}` (ignored), 042 `\cline` and `\multicolumn` (approximated), 073 (Chinese in `\text`; the test host has no font), 107 `\ce` (`mhchem` is off).
- **Failed:** 091, `tikzcd`.
- The coverage study found 25 refused and 6 drawn wrongly by RaTeX 0.1.16 alone.

**Four comparisons with LaTeX:**

- **By eye** (2026-12-24, by Claude alone): all 203 pictures side by side with pdflatex. No formula in state `Clean` was found to be wrong; the small differences are below. One was missed: `\pmb` was not bold (above). LaTeX gave no usable picture for 067, 073, 093, 095, 108, 114 and the two `\DeclareMathOperator` of the short ones, so those were judged without it.
- **By the size of the box:** 187 formulas of which LaTeX can give one, measured by `scripts/latex-sizes.py` with pdflatex (TeX Live 2026). A test compares width, height and depth. Every length may differ by 0.2 em. Beyond that a width may be 2 % more or 12 % less, because LaTeX has a wider font for scripts and KaTeX makes the same letters smaller. The 20 that differ by more are listed in `tests/corpus.rs`, each with its reason, and the test fails if one of them comes near without leaving the list.
- **By the place of each sign:** 151 letters, digits and rules of 37 formulas, from the DVI file that LaTeX makes (`scripts/latex-places.py`, `tests/places.txt`). Nothing in that table comes from this crate. Baselines agree to 0.01 em. Across, a sign agrees to 0.01 em in a formula without scripts and to 0.23 em in one with them, for the reason above. Five formulas differ by more and are listed in `tests/places.rs`.
- **By the place in the line:** 32 displays that need its width, in lines of 34.5 and 20 em, from the same script (`tests/lines.txt`), to 0.01 em in both directions. Two differ and are listed in `tests/spread.rs`: LaTeX sets the number of a `multline` of one row beside that row and not at the edge, and RaTeX sets a row 0.1 em closer to a high one.

**An empty last cell.** RaTeX drops the last row of an array if its last cell is empty, whatever stands in the others: `c&\end{matrix}` lost its `c`, without an error. `flalign` is often written like that, and so is every table that is being typed. `\begin` now puts an empty group into such a cell. A row that comes from a macro of the user and ends in `&` is still lost.

**Small differences that stay:** arrows with text have a shortest and a longest form; `\dddot` has wider dots; `\sideset` puts the width of the right scripts on the left too; the two left scripts of `\prescript` begin at one line and do not end at one; a root sign and what `\left` stretches are not bold in `\boldsymbol`; `\mod` in a line of text has the space of a display; `\bra{a}\ket{b}` are two brackets, which `physics` joins; the index of a root stands 0.35 em further to the right, and the root 0.19 em; the sides of the frame of `\boxed` reach over its corners; what is below a brace stands 0.09 em closer to it; the rows of `smallmatrix` are 0.03 em further apart; a space in `\text` is 0.25 em wide and not 0.33 em.

### Tests of R2

- **Recovery,** `tests/recovery.rs`: exact pictures and exact numbers of readings for what is unknown, open, missing or unreadable. Of the 7,375 beginnings of the corpus formulas, as they appear while one types, 6,167 put something on the page that is not red: 936 without a mark and 5,231 with one. 6 are a reference to a label that does not exist, whose key is red. 25 are right and draw nothing, and 1,177 are shown as source. No one takes more than 11 readings. The test asks for exactly these numbers. (The number given before, 6,195, counted those that draw nothing, and lines without a width.)
- **Fonts and numbers,** `tests/fonts.rs`, `tests/engine.rs`: a font reaches everything inside it, operators keep their space, colours are roles, equation numbers stand aside and are counted, a wrong text of definitions is not used and its error is kept, a formula defines nothing for the next.
- **Meaning,** `tests/meaning.rs`: `\providecommand` leaves what is defined, in whatever way, and replaces each of the names that LaTeX lacks; all 361 pairs of 19 names of environments; wrong numbers of columns; both ends of a row; one `\tag`; the size of a paired delimiter.
- **Links,** `tests/links.rs`: targets, classes and rectangles, these against sizes that the source states; a link changes no size; no written colour makes one.
- **Cost,** `tests/cost.rs`: the counts above.
- **Counts:** a stored formula is neither parsed nor laid out. The limits stand in the tests as numbers, not as the constants they check.
- **Hostile input,** `tests/hostile.rs`: random pieces, damaged corpus formulas, and formulas made to hurt end within the bound with finite sizes. A heavy run (`--ignored`, in release) has 400,000 of them. On 2026-12-24 it found a repair inside of a stretch that was already given up, which panicked. That is fixed, has its own cases, and the invariant is asserted in debug builds. After the repairs of 2026-12-25 the ordinary run covered 3,000 random texts, damaged formulas and difficult inputs. The Linux release run at `39e691bb9` also passed `many_random_formulas_do_no_harm` with four seeds of 100,000 texts each and the damaged corpus. Since the second review, these hold arguments of more than 4 KiB of Chinese for every macro of this crate, and an unknown command with a name as long.
- **Negative controls:** 26 defects were planted by hand one at a time on 2026-12-24, such as a macro that is not marked, a key without the style, or a cell that swallows the next. The tests caught 25. The bound on the columns that `*{n}{…}` writes out was not watched; it has a test now, which catches that defect.
- **Negative controls of the repairs of 2026-12-25:** 40 defects were planted by a script one at a time, in definitions, the store, macros, environments, bold, links, costs, target classes and places. The tests now catch all 40. Six passed at first and have a test each since then: the formulas of old definitions kept their text alive, the names of nested environments were not compared, a link had the place of the first layout, or of its last copy only (two defects), and one place could be filled without a bound. Two more were planted and dropped: one changed nothing, and the other showed that a group around every link was not needed, which is removed.
- **Negative controls of the repairs after the second review:** 20 defects, planted in the same way on the same day, and all are caught. Three passed at first and have a case each since then: an address that ends at its first inner brace, a `\let` to another command that did not count as a definition, and a kept name of an environment with a place of its own.

### Side-by-side pictures (D87, 2026-12-26 UTC)

The [comparison script](../../crates/deve-render/scripts/latex-pairs.py)
pairs every formula with its own TeX document. Start in a clean checkout.
Use the packages from `scripts/latex-sizes.py` and the four additions
below. The comparison needs Python 3,
TeX Live, `pdfinfo` and `pdftoppm`. Run on trusted repository inputs.
The test has no host fonts. It draws a failed formula as a blank image.
This tests the formula library. The document view has its own source
fallback, scrolling and paper boundaries.

```bash
set -euo pipefail
out=$(mktemp -d)
tests=crates/deve-render/src/math/tests
scripts=crates/deve-render/scripts
unset DEVE_PICTURES DEVE_FORMULAS DEVE_TABLE DEVE_LATEX
python3 -B "$scripts/test_latex_pairs.py"
cut -f1 "$tests/commands.txt" > "$out/commands.formulas"
for group in corpus commands; do
    mkdir "$out/$group"
    (
        export DEVE_PICTURES="$out/$group"
        if [ "$group" = commands ]; then export DEVE_FORMULAS="$out/commands.formulas"; fi
        cargo test --locked --release -p deve-render --lib -- --ignored --exact \
            math::tests::picture::pictures --nocapture --test-threads=1
    ) > "$out/$group.log" 2>&1
done
digest=$(python3 -B "$scripts/latex-pairs.py" "$out")
python3 -B "$scripts/latex-pairs.py" "$out" "$out/pairs" --expect "$digest"
printf '%s\n' "$out/pairs/index.html"
```

The page gives the capture digest, source, state, engine and warnings.
The final `manifest.json` lists the digest of the index, then the two
images and the TeX input for every pair. A matching digest binds inputs
and pictures. It cannot date a capture. Compare the original-size images
and keep separate judgments by ID, including any qualifications of the
reference. An unresolved label in an isolated formula has no earlier
equation to name.

On the original render build `75b15fa68`, two Codex reviewers
independently inspected the 115 corpus and 88
command pictures against 199 initial references and four supplements.
The final set has 200 pdfTeX and three XeTeX references. The additions
are `unicode-math` with Latin Modern Math for 067 and 108, `xeCJK` with
Fandol Song for 073, and `braket` with pdfTeX for 114. Five declaration
examples move the declaration to the preamble. The original table of
187 measured boxes stays a separate comparison.

- The old test canvas cut the fraction in `commands-084` and
  `corpus-100`. The picture tool now includes the paths of the ink,
  including strokes outside the height or width requested by TeX.
  Both reviewers independently rechecked the two changed pictures. The other 201
  were unchanged. This repair leaves the product layout alone.
- Both noted that successive extensible arrows touch in `corpus-089`.
  The first two tips form a cross. This affects a `Clean` picture.
  The two bars between adjacent `\bra` and `\ket` in 113, the left
  scripts of `\prescript` and the lighter stretched or radical signs
  are among the differences recorded above. Crowded cancellations in
  070 and dots in 065 also warrant care when reading. Some reference
  pictures of hollow 1 and individual delimiters are themselves
  ambiguous.
- The marked 042, 073 and 107 show the limits of partial arrays, a
  missing host font and `\ce` without `mhchem`. The failed 091 has
  no drawing of its diagram. A blank `\strut` in `commands-055` is
  expected. No change of supported constructs follows.

A separate test of actual viewport painting at `75b15fa68` found two
problems. A fraction with suppressed height and depth disappears when
the last pixel of its row scrolls away even though the fraction still
has strokes inside the viewport. On paper without margins, its ink
can also reach the gap between sheets. The picture comparisons do not
close these cases, the application gate or the matrix row.

**Follow-up, 2026-12-26.** Both are closed in R4: "Ink outside a line", and
the clip of each sheet (D139).

For 089 keep the relation boxes and their labels at the positions chosen
by TeX layout. Give the facing ends of directly adjacent extensible arrows
a bearing of 1/18 em each inside the boxes. An explicit kern, even of
zero, separates the two boxes for this rule. No space is inserted in
the list. Adding 2 mu would push
`\xrightarrow{}\xleftarrow{}\kern1635.4em` over the 1638.4 em limit,
turning a clean formula into a failed one.

The parser counts extensible arrows during correction. With at least two,
walk the finished boxes before drawing. In RaTeX 0.1.16 the relevant
siblings are limits boxes with an upper label and a full-width filled
polygon. Array cells, operator labels and separate lists are handled
independently. Recheck this shape when updating RaTeX. The walk takes
linear work in the boxes and path commands and a stack of references
bounded by the number of boxes.

At each polygon vertex interpolate the horizontal displacement between
the two end shifts over the middle 1/8 em, holding it constant elsewhere.
The map is continuous. In real arithmetic its x slope on the middle
interval is at least 1 − 8 × (2/18) = 1/9. It is 1 on either side.
The first and last 0.379 em move rigidly even at the minimum width,
since 0.888/2 − 1/16 = 0.3815. Equal vertices in the same path stay
equal. This argument concerns vertices. The renderer joins the new
vertices with straight edges. It gives no general polygon topology
guarantee, TeX spacing rule or minimum clearance in pixels at every scale.

Four of the first six controls failed on the touching tips, including
the content-layer raster at 40 px/em. All six passed with the change.
A seventh checks all 22 extensible relations with three copies of each.
The 1,040-arrow line and the short case near the width limit both stay
clean. The package passed 438 regular tests, with 15 ignored, and both
clippy targets. Keep the first picture review above as a record of
its own revision.

At `8b8629e83` the 203 fresh pairs (200 pdfLaTeX, three XeLaTeX)
differed from the preceding comparison in 089 alone. Two independent
Codex readers compared that result with LaTeX. One read the new picture
before seeing the reference. Both distinguished all six relations, their
directions and labels. A narrow gap remains visible at the facing tips
at this size. Several arrows are longer than in LaTeX.

Qwen4-Max reviewed the change and its argument separately. The slope
and the scope of equal vertices above answer its two qualifications.
The tests now check rigid end vertices in triples of each of the 22
relations, pin both double-headed arrows with empty labels at 0.888 em
and verify the two arrows in an unused math choice enable the negative
control.

## R3: layout

Written before its code (2026-12-25).

### What it makes real

`Resources::new`, `Settings` with `mode`, `metrics`, `macros` and `alerts`, `View` with all its methods, and of `Layout` the queries about places, lines, links and objects. A field or a name of the interface that belongs to a later part is added by that part and does not exist before, so none is there without effect:

| Part | Adds |
|---|---|
| R4 | `Settings::palette`, `Layout::paint` |
| R5 | `Settings::table` and `Metrics::placeholder`; `Input::now`, `pointer_down` and `reveal`; what the selections reveal; `companion`, `float`, `revealed`; `next_update` and `wanted`; `ObjectKind::Image` and `Diagram`, and the store of these in `Resources`; tables as tables |
| R6 | `Settings::flow`, `Scroll::Page`, `page`, `pages`, `paint_page` |

R8 has added `unread` to `Report` and `Progress`.

```rust
pub struct Font { pub data: Arc<dyn AsRef<[u8]> + Send + Sync>, pub index: u32 }
impl Resources {
    pub fn new(fonts: Vec<Font>, limits: Limits) -> Result<Self, FontError>;    // FontError { index, .. }
}
pub struct Settings { pub mode: Mode, pub metrics: Metrics, pub macros: Arc<str>, pub alerts: [Arc<str>; 5] }
pub struct Metrics {
    pub text: Type, pub code: Type, pub headings: [Type; 6],
    pub gap: Length,            // Preview: in place of the blank lines between two blocks
    pub indent: Length,         // of a list item, a quote and a footnote
    pub padding: Length,        // around code
    pub space: Length,          // least space between a formula and the upper and lower edge of its line
    pub margin: Length,         // least space at the sides
    pub column: Length,         // the widest text; a wider viewport has it in the middle
}
impl Type { pub fn new(family: &str, size: f32, line: f32, weight: u16) -> Option<Self>; }
```

`Length` is finite, not negative and at most 65,536. `size` and `line` of a `Type` are at least 1, so every line has a height and every frame an end. `alerts` are the titles in place of `[!NOTE]` and the others, in the user's language (ADR 0023).

### From a block to rows

| Module | What it does |
|---|---|
| `shown.rs` | The displayed text of a block, and for each piece of it the source: the same bytes, a replacement, or nothing. Formulas and task boxes are U+FFFC. It cuts the text into *units*, each of which ends hard |
| `fonts/` | The host's faces, and which one draws a character |
| `text/` | One unit to clusters with widths (`shape.rs`), and these to rows (`rows.rs`) |
| `math/spread.rs` | The parts of a formula that move with the width of the line |
| `block.rs` | A block to rows and frames: indentation, markers, bars, panels, formulas in the middle, numbers at the edge |
| `heights.rs` | The height index |
| `stops.rs` | The places for a caret in a block |
| `view.rs`, `query.rs` | One frame, and the answers |

**The unit of shaping and of direction** is a source line in `Live` and in `Source`, and a paragraph in `Preview`, where a soft break is a space except between two visible Han characters (D130). So in `Live` a long paragraph is shaped line by line. Each unit has the direction of its first strong character, and one from right to left stands at the right edge. A display formula is a unit of its own.

**cosmic-text gives levels, words and glyphs. The rows are ours.** Its own `layout` was tried on 2026-12-25, and does not keep what "Queries" promises:

- `ab    cd` in a line for two letters gives a row with one blank, and two of the four blanks are in no row. So offsets of the source would have no place.
- A row may end wherever the direction changes, also inside of a word.
- To shape one line, it goes through all changes of style for each word: O(words × changes). A line with many formulas or bold words costs their square.

So there is still one engine that breaks lines, for text and formulas alike:

1. `ShapeLine` with `Shaping::Basic`, in one style, over the whole unit. It gives the levels (UAX 9) and the words between two places where a line may break (UAX 14). Its glyphs are dropped.
2. Each word is shaped for itself, once for each stretch of one face. **A formula is not shaped:** it is a cluster with the width of its box. For the first step it is a letter without a direction, so no line breaks between a formula and a letter, a comma or a bracket beside it, as in TeX.
3. Rows are filled from the start. A line may break between two words of one direction, and after a blank. It does not break between two signs of ASCII punctuation, so that `!=` in code stays one sign where the font has one. A word that is longer than a row begins a row and is cut between two clusters. Every row takes at least one. **Blanks at the end of a row belong to it and take no width.** So each cluster is in exactly one row.
4. The clusters of a row are brought into visual order (UAX 9, L2), blanks at its end with the direction of the unit (L1).

Horizontal caret movement uses this same order. For example, in the preview of `אבג![](#a)a` followed by U+FEFF and 😀 at width 90, two zero-width cells of opposite directions share a coordinate. Sorting by x then by the direction of just one cell gave contradictory comparisons. Going left from the end of the Hebrew text and back landed eight units away. Each cell now keeps its cluster's resolved level in the byte that held the direction. A reversal keeps the cells of a cluster together. They reverse within it an odd number of times exactly at an odd level. This gives the order of placement even for ligatures. The order takes one walk per level and two temporary arrays (one byte and one index per cell). Walking it backwards reuses the index array. The regression is in `tests::query::visual_step_returns_past_a_zero_width_cell_at_a_bidi_boundary` and a separate recursive ordering checks generated rows in `text::tests::visual_steps_visit_clusters_in_paint_order`.

This is O(n) for a unit of n bytes, with the levels of direction as a factor, at most 126, and for marks that no face has the number of faces.

**Widths are added in `f64`.** Glyphs and results stay in `f32`. A sum of `f32` depends on the order, and a row is measured in that of the text and placed in that of sight. For 20,000 letters of two directions the two differed by 12 units.

**A tab goes to the next stop,** and never by less than a thousandth of the distance between two. It does so inside of a word too: no line breaks between a tab and a comma or a mark behind it. **A blank that no font has** is 0.6 em wide and draws no box.

**A formula** has the size of the text around it. One that is wider than its row is made smaller, together with its number. One without a picture is its source, in the type of code.

**What stands beside what** follows from the marks alone:

- A break ends its line only if something visible follows in the block. So `<br>` before a line ending counts once, and a line whose content is hidden is no line.
- Beside a display formula no blank and no empty line is shown, as in TeX. One that is larger than TeX's largest dimension (1638.4 em) is its source.
- Code in a line goes with the size of that line: in a heading it is larger. The number of a footnote is raised and small, by TeX's ratios.
- Containers indent by `indent` each, but the text keeps 10 em where there are as many. The box of a task is an object in the text, with a stop on either side, and stands in place of the bullet.
- In `Source` nothing is indented, and there are no panels.

**The baseline** of a row comes from the first face of its type and not from the one that a sign was found in, so all lines of a text have one height. Only a formula makes a row higher.

**`multline`, `flalign`, multi-pair `align` and texts between rows** (`\intertext`, `\shortintertext`) need the width of the line. It is not an input of their reading. A formula is laid out once, to *pieces* that keep their shape: a row of `multline`, a pair of columns of `flalign`, the rows between two texts, a word of a text, the numbers of some rows. Any other formula is one piece, and its numbers are another. A piece names how it finds its place:

| Piece | Its left edge in a line of width `w` |
|---|---|
| A whole formula, or rows beside a text | In the middle, or as near to it as the number leaves room |
| A row of `multline`, a pair of columns | At a share of `w`, and a constant beyond it |
| Numbers | At the right end |
| A word | A blank behind the word before it, or at the left end, one row lower |

One pass over the pieces, O(pieces), gives the places for a width. So a new width reads no formula again. The width of a formula is that of the narrowest line that has room for it; in a narrower one everything becomes smaller together.

- The distances are those of amsmath and mathtools, and are compared with LaTeX.
- **A text between rows is broken into rows** at its blanks and between Chinese signs, ragged at the right. A group or a formula in it is one word. What stands below moves down. Without this one long sentence would make its whole display small on a phone.
- `multline` has one number, as in LaTeX: that of a `\tag` in any row, or the next one at the last row, or none if a row has `\notag`.
- **Where LaTeX has no such display,** it is drawn as near as possible and carries the error mark: one that is not the whole formula, one in a line of text, a text between the rows of `multline` or `aligned`.

### Fonts

The host's list is grouped into families by the names in the fonts. A character is drawn by the family of its `Type` if that has it, else by the first family of the list that has it, and at last by the formula fonts, which have Latin letters and signs. Then it is a box. Within a family the face nearest in slant and weight counts; a bold or slanted one that is missing is made from the other. A character with its marks is one piece and takes one face. One that asks for a picture (U+FE0F) takes a face with colours first.

**cosmic-text never looks for a font.** Each face has a name of its own there, every text names its face, and only characters that this face has are given to it. Its own fallback cannot follow the order of the list, since it goes by weight and slant first and by lists for each system. And it loads one face after the other for a character that is in none. One case is left where it looks: a mark that no face has together with its character. For n of them its search takes n² steps. So it gets less than 8 KiB at once: a stretch that has 4 KiB takes nothing more in, and a grapheme over 4 KiB is one box. A word of more than 4 KiB loses the kerning, a ligature or the joined form of an Arabic letter where it is divided.

A face is refused, with its index, if it cannot be read, has no name, or has no units in an em. All are read once in `new`. The data stays the host's.

### The places in a block

A **stop** is a boundary of a grapheme in the displayed text that is not inside of a replacement. An object is always a grapheme of its own, also with an accent behind it. Each stop has two names: the end of the last visible piece before it, and the start of the first one after it. At the start and the end of a unit there is one, since hidden syntax there has nothing on its other side. A place in that syntax belongs to its line for both affinities: in `a\n> b` the place before `>` goes to the start of `b` and not to the end of `a`. A block that shows nothing has no row and no stop. `NoSuchPlace` is also the answer in a document that shows nothing at all, and `hit` gives offset 0 there.

**Blank lines** are rows in `Live` and in `Source`, and one `gap` without a stop in `Preview`. **Definitions and front matter** are source in `Live`, and nothing in `Preview`, as in HTML.

### Heights

A Fenwick tree over the blocks, each node with a height and with the number of estimates below it. It answers "which block is at y", "where is block b", "how many estimates lie between" and "which is the next estimate" in O(log B), and takes a new height in O(log B). A new list of blocks builds it again in O(B), beside a parse that is O(text) anyway.

**Heights are whole multiples of 1/64,** and the tree adds integers. With `f32` a tree that was updated would differ from a fresh one, and a long document would lose the last pixel. A block that shows nothing has the height 0 and is never laid out, so a frame passes over 100,000 definitions in one step.

A layout is kept under the `BlockId`, for the settings and the width it was made with. The palette is not among these. What R5 adds (revealed ranges, sizes of images) belongs to the key of the block that has it. For numbers and references a block remembers which ones it used ("R8").

### The steps of an update

1. Blocks that did not change keep their height and their layout.
2. The line that stays is found in the layout before: the one with the head of the main selection if it was on screen, else the first visible one, and if there is only a preview or the end of a panel on screen, the last one above. If the text has changed since, the head is the earlier one, brought along by `Document::map`. A movement is applied to it.
3. Its block is laid out, then the ones below up to one screen beyond the viewport, and the ones above likewise. Positions are measured from the line that stays, so a height that comes out differently moves the others. If a movement takes that line further away than one screen, the height index says what comes on screen, and what lies between is not laid out.
4. At the ends of the document the position is cut, and step 3 fills what came into view.
5. Layouts further away are dropped; their heights stay. If no line is near, as between two long stretches without text, the next one is kept as well, so that every point has a nearest line.

**What is laid out depends on what is where on the screen** and not on the block that the frame began with. So an update without news lays out nothing, drops nothing and keeps the stamp.

**Counted, not timed:** the blocks that an `update` lays out, the words it shapes, and the faces of the host in use.

### Tests of R3

They need fonts that every machine has. A small builder in the test code makes them, with known widths, letters of Latin, Hebrew and Chinese, a ligature, a mark, and defects. The formula fonts serve as real ones.

- The displayed text of random documents in all three modes: the pieces cover source and text, every stop has a name that leads back to it, nothing visible lies between the two names of a stop, and `Source` has the lines of the text.
- The rows and frames of each kind of block, with their places. For random documents the height that is known without a layout is the one with it.
- Rows against a plain second implementation that tries every break, on random words, blanks, objects, directions and widths. The order against UAX 9 on single clusters.
- **Queries,** `tests/query.rs`, on random texts and widths: every offset of a text has a caret. `Next` from the start meets every stop once, and `Previous` the same ones backwards. A `hit` on a caret gives its place. `Left` and `Right` undo each other, and without a change of direction they are `Previous` and `Next`. `Up` and `Down` go to the next row that has a stop.
- **The words of the editor,** `tests/query.rs`: in the random documents every passage is the displayed lines between two hard ends, and the two places around each of its characters are stops of the caret. From its ends a step leads to another passage, and each U+FFFC to its object or to none. Fourteen planted defects are caught (2026-12-26).
- **The view,** `tests/view.rs`: after any edits, movements and changes of size and settings, what is on screen equals what a new view shows at that place, and every height that is known is the right one. One stamp has one set of answers, and an update without news keeps it.
- A view without height gives the same answers as one that shows all, after one `prepare` for each question. Under its stamp no answer changes meanwhile.
- A line that stays keeps its place to 1/64 while all else changes. The sequences B1, B2, B5 and B6.
- The costs above, as numbers; a unit with 4 times the words and styles takes 4 times the steps.
- **Displays over the line,** `math/tests/spread.rs`: against LaTeX ("Four comparisons"); one array in parts is the same array as in one piece; a text is broken as the line needs it; what LaTeX does not have is marked. 3,000 random displays of six environments keep every piece inside of the line. A new width moves the parts and reads no formula.
- No panic: no fonts, a width of 0, each of the seven characters that separate paragraphs in UAX 9 (compared with cosmic-text's own reading over the first 65,536 characters), a mark behind a formula. In a line of any width, 0 included, every place is a finite number; before 2026-12-25 a display with a number had none in a line without width.
- **Negative controls:** 96 defects were planted by a script one at a time (2026-12-25): heights, stops, rows, shaping, fonts, displayed text, blocks, the view, the queries, and displays over the line. 85 were caught at once, and one made `advance` run without end. Ten passed at first and have a test each since then, which catches them: a protected blank beside a plain one, the width of a sign that no font has, the bound on the kept choices of faces, a font with absurd heights, NUL in `Source`, lines of a block below the screen, a point in a gap, a point beside an object, the rule above a text between rows, and a last row that ends in the empty cells of `\multicolumn`.

## R8: numbers, labels and references

Written before its code (2026-12-25). "Numbers, labels and references" says what is shown and when; this is how.

| Module | What it does |
|---|---|
| `math/names.rs` | What one formula says about itself (its *census*), and putting numbers and references into it |
| `numbers.rs` | The list of the formulas that take part, and the table that is made from it: the first number of each, and what each label names |
| `view.rs` | Reads in portions, and finds the blocks that read otherwise |

**From the source to the census.** `\label`, `\ref` and `\eqref` leave a mark in the formula: a node that draws nothing or the red key, with the key as its name. The key is one token there, so no character of it matters. After the reading one pass takes the labels out and gives each to the `\tag` or the number of its row: the innermost row that can have one, or else the `\tag` outside of every environment. They have to go: RaTeX draws the `+` of `a+\label{x}b` as a sign and not as an operator if any node stands behind it. RaTeX wants `\tag` and `\notag` at the end of their row, so these two read the labels behind them first and put them in front.

The census is how many numbers there are, for each label the k-th of them or the content of its `\tag`, and the keys that are referred to. It is made from what is drawn: after the one number of `multline` and the rows that are gone. References are still marks then, so no `3` in a tag is taken for a number of RaTeX's. A formula that cannot be read has an empty census.

**The store** of `Limits::formulas` gives an eighth to the censuses. They go with their definitions, like the formulas.

**One reading serves both** while one types: the last formula that was read is kept until it is laid out. The others are read once for the census and once for the drawing, since a tree of RaTeX is far larger than its source and holding thousands of them is no choice for a small server.

**What a drawing depends on,** beside the source, the macros and the style:

- its *place:* how many numbers stand before it, or that this is not known, and whether one of its labels was defined before;
- the value of each key in it.

These are parts of its key in the store, but only where the census says that they matter. So a matrix is the same formula under any number.

**A value** is not known, missing, a number, or a tag. A tag is its nodes together with their text without places in the source. The nodes of RaTeX cannot be compared, and the text can: a tag is the same if another part of its formula changes. The references inside of it are replaced when the table is made.

**The list** has the display formulas that can take part, in the order of the text, each with its census if it is read. A new text takes the censuses of the blocks that are the same from the old list, O(blocks), beside the list of blocks that is made anyway. The list does not depend on the mode or the width: `Source` keeps it, reads nothing and reports 0.

**A reference in a tag (D130).** Keep its occurrence and the number of labels before that tag in the formula. Compare the position of the first definition with this limit. Two occurrences of the same key in one formula can have different values because an ordinary reference can see a later definition. The order of a held table stays with it.

**The table** is made from the list in one pass from the top to the first formula that is not read, O(formulas + labels). It is made only if a formula came, went, moved or was read, so typing in a paragraph does not touch it. A table never changes; a new one takes its place. That is all that R5 needs to hold it while the pointer is down.

**Each block remembers what it used:** the places of its formulas and the values of its keys, as long as its height is known. When a new table comes, the blocks that would read otherwise lose their layout, and their height becomes an estimate again. That is one pass over the blocks, before anything is laid out.

**Under one stamp** `advance` puts what it reads into the list, where no answer sees it. When everything is read it makes the next table, and lays out blocks with that one: those with an estimate, and those that read otherwise there. `prepare` uses the table of the stamp, since its answers belong to it. So the two can disagree about one block, and its height then counts only if it is right for the newest table. The next `update` makes its table from the same list, and everything that agrees with it stays.

**When `advance` has nothing left,** the next `update` is exact, if the text, the settings and the width are the same.

### Steps of an update, with numbers

Between the new list of blocks and the line that stays: up to 64 formulas are read, the table is made if the list changed, and the blocks that read otherwise become estimates. All that follows is as before. A new table is news, so the stamp changes, also if nothing on screen does: the report can be `exact` now.

### Tests of R8

- **Against LaTeX,** `math/tests/names.txt` from `scripts/latex-names.py`: how many numbers each display takes and what each label names, by the `.aux` file that LaTeX writes. The differences above are listed in the test.
- **The census is what is drawn:** it counts as many numbers as the drawing shows, over the corpus and over random pieces. The list of a document has the displays that the layout asks for and no others, in its order.
- **The table against a plain second one,** which reads the text from the top and knows neither the list nor the portions: after any edits, in any portions, at any place, with any macros and in any mode, each formula has its number and its values, or they are empty while something is unread. The invariants of the view are checked after each step. In the end everything on screen is what a new view of the same text shows, and every height is the right one.
- **Ends:** `advance` with nothing left is followed by an exact `update`, for any size of the portions.
- **Under one stamp** no answer changes while `advance` and `prepare` read.
- **Counted:** a key in a paragraph reads no formula, one in a formula reads that one once, and a number that changes lays out the blocks that show it and no others.
- **Bounds:** tags that refer to tags, hundreds of references to a long one, keys with any characters.
- **Negative controls:** a script plants 83 defects one at a time (2026-12-25): in the list, the table, what a block remembers, the view, the census, the values, the store and the commands. All are caught. At first 16 were not. Two stood in code that was not needed, which is gone, and one changed nothing that can be seen. Two showed that a stamp could stand for two reports, one `exact` and one not; a new table is news since then. The others have a test now: the random test had compared the table with one made by the same code, and it had never called `prepare` and `advance` under one stamp.
- `heavy_numbers_after_anything` is the random test with 150,000 texts, for the acceptance. **Not run yet.**

## R5: what is revealed, tables, images and previews

Written before its code (2026-12-25). "What is revealed" and "Images and diagrams" say what is shown and when; this is how.

| Module | What it does |
|---|---|
| `reveal.rs` | From the selections to the parts of each block that are source. Pure, and it reads the model alone |
| `table.rs` | The widths of the columns, and which row of which cell lies at a point |
| `externals.rs` | The store of images and diagrams, in `Resources` |
| `preview.rs`, `view/previews.rs` | What has a preview, when it is made anew, what is shown until then, and where it stands |
| `view/press.rs` | What stays while the pointer is down |
| `shown.rs`, `block.rs`, `view.rs` | Take the parts, the sizes and the previews as further inputs of a block |

### What a block is made from

Its text, the settings and the width, and now also: the parts that are source, the numbers it uses, the state of each of its images, and the room for a companion. The view keeps these beside the height of the block, relative to its start. **A layout and a height hold as long as all of them are the same.** So a block that only moved keeps its layout, and an update without news lays out nothing.

- **When a selection moves,** the blocks to look at are those that it touched before or touches now, O(their number). After Select All these are all blocks, and every height is an estimate until `advance` has been there. The old height is the estimate.
- **A block that shows nothing** has the height 0 and is never laid out. A revealed one is not such a block, so a caret in a hidden comment opens it.

### The parts that are source

**A line is source or it is not.** In a paragraph the parts are whole lines: those that a selection touches, and those that a formula, a link, a comment or another inline construct reaches from there across a line ending, and so on. A caret at either end of a line touches it. A heading is revealed whole, so that the line under a title is there too.

**The text beside the syntax does not move.** What stands before the text of a line (`- `, `1. `, `> `) hangs in the indentation, where the bullet was, as far as there is room. So a caret that goes through a list moves nothing. The box of a task becomes `[ ]` in its place. The bar of a quote, the panel of code and the height of a heading stay. A block of another kind is revealed whole, and is shown as it is written, from its indentation on.

- **In an empty line of a quote** one blank behind the last `>` hangs too, so the caret stands where the text will begin.
- Syntax is faint. The text in it keeps its style, a formula is in the type of code, and a link covers all of its source.
- **`Input::reveal`** works like a selection, and in `Live` only. A read-only view that offers it is one in `Live`.

### Tables

**A cell is a unit of the text, or several with `<br>`,** in the order of the source. What is new is its place: until now the rows of a block stood one below the other. Now a block can have a *grid:* the edges of the columns, and for each row of the table its height and the rows of text in each cell. Five questions depend on it, and nothing else does:

| Question | In a table |
|---|---|
| Which row of text is at a point | By its height the row of the table, by its distance from the left the cell, and in it by its height again |
| `Up`, `Down` | In the cell; from its first or last row on to the next row of the table, into the cell at `x` |
| Into a block from above or below | The first or the last row of the table, and there the cell at `x` |
| What is on screen | The rows of the table that are, and in them the rows of text that are |
| The first line on screen | The first one of these in the text |

`Left`, `Right`, `Next` and `Previous` go by the text, so from the end of a cell into the next one.

- **A cell that the source does not have,** at the end of a short row, is drawn empty and has no stop. It would have the same place as the end of the cell before it, and what is typed there would go into that one. An empty cell between two `|` has a stop, in the middle of its blanks.
- **The delimiter row and cells beyond the header** are not shown. A caret in them, or after the last `|` of a row, is in no cell, so the whole table is source (D139).
- **A cell that is source** shows everything between its `|`, blanks included, so that a blank can be typed at its end. Those before the text hang in the padding.

**The columns.** Each has the width that it needs for every cell in one row, if they fit together. If not, the widest ones give way: there is one level, no column is wider than that, and those that need less keep what they need. No column goes below its longest word, unless even these do not fit together; then the same rule goes by the longest words, and what is too long is cut like any word. A formula or an image counts as a word, and becomes smaller with its column. So no table is wider than the text and nothing scrolls sideways, on a phone neither (D139). O(cells + columns × log columns), and each cell is shaped once.

**The padding** is that of code at the left and at the right, and half of it above and below. All of it together takes at most half of the width. A blank at the end of the widest cell stands in it, so one sees it when it is typed.

**The rows.** In a row of the table, the first rows of text stand on one baseline, as in LaTeX's `tabular`. The header is bold. A column whose delimiter has no `:` follows the direction of each text.

### Images and diagrams

**An image in the text is an object** as wide as it is, or smaller if its row is narrower. It stands on the baseline. A diagram stands alone in the middle of its line, like a display formula. While its size is not known, either has that of `Metrics::placeholder`.

| State | An image shows | A diagram shows |
|---|---|---|
| `Wanted`, `Loading` | A box of the size for these | The same |
| `Ready` | A box of its size | The same |
| `Blocked` | Its alternative text and, faint, its address | Its source, as code |
| `Failed` | Its source, marked as an error | The same |

It is one object in each state, so a `hit` names it for a gesture. An address or a source of an image is cut after 256 characters, with `…`: an image can be written as megabytes of `data:`. Of the alternative text only the letters count: a link in it leads nowhere, an image in it is not loaded, and a formula in it has no number. A Mermaid fence without a text is code. An image with neither a text nor an address, `![]()`, shows nothing.

The text in place of an image stands between U+2068 and U+2069, which isolate its direction. So its letters stay together between others of either direction, and the caret beside it is not among them. Signs of its own for an isolation, an embedding or an override (U+2066 to U+2069, U+202A to U+202E) are left out, since one of them could end the isolation too early or keep it from its end.

**An entry begins when a view shows it,** in `update` or in `advance`. An image in a line that is source has none, so typing an address asks for no file. Each block that shows an entry holds it, and so does a preview. `wanted` lists the entries of the document that are held and still `Wanted`. One that nobody holds stays for an undo; of these the last 1,024 are kept.

**A height that waits for a size** is no estimate, since laying out the block again would not help. It is counted by itself: `remaining` leaves it out, and `exact` is false.

**A new state** is seen by the next update of every view, which then looks at the blocks that show the entry, O(blocks). Without a new state this takes O(1).

### Previews

**A preview is the object laid out by itself:** the same function with the same inputs, only that nothing is source and nothing else of the block is shown, also no bullet and no bar. So its numbers, its links and its places in the source need no code of their own. The companion and the float differ only in where they stand.

- **Every display formula has a companion,** also in the middle of a paragraph. It stands below the last line of the source of its object. A display formula **in a cell of a table** has the float instead, since a cell has no room below its source.
- **The block has a room** for its companion, and depends on it through three things only: where the source ends, how high the preview is, and whether it still waits for a size. So a letter that leaves the height as it is moves nothing and lays out no other block. The room is below the panel of a fence, and the bars of quotes go on beside it.
- **The float** has a panel with padding at its left and right. It begins at the left end of the source in the row beside it, and is moved to the left, or made smaller, if it does not fit. It keeps its side while it fits there; if neither side has room, it is below.
- **Only the main selection** has previews, and only in `Live`. A formula in an alternative text has none, since it is not drawn there either.
- **"Inside"** counts both ends of the object: a click on a formula puts the caret at one of them, and so does typing the last `$`.

**When it is made anew.** A preview knows the source and the time of its last try. If the source is the same, everything else applies at once: a number, a size, a setting. If it is another one, there is a new try as soon as the interval since the last one is over, and `next_update` is that time. So the first change after a pause is shown at once, there is at most one try in an interval, and the last change is always shown. The interval is one constant, 100 ms until 6a has tried it.

Only `update` tries. `prepare` and `advance` take the room as it is. Another width or other settings begin anew, with no earlier picture, and so does a pane that was hidden.

`now` is only compared with earlier values of itself. One that is before the last try counts as after the interval, so a clock that was set back stops no preview.

| The last try | Shown | State |
|---|---|---|
| Drew something, also if a part of it is red (D139) | It | `Current`, or `Waiting` if the source is another one by now |
| Is a diagram without a result | The last good one, or a box of the size for these | `Waiting` |
| Drew nothing | The last good one | `Dimmed` |
| Drew nothing, and there is no good one | A mark, one line high | `Failed` |
| Is an empty formula, or a diagram that is `Blocked` | No preview | |

**After an edit it is the same preview** if its object, brought along by `Document::map`, meets the new one and is of the same kind. If not, it begins anew.

While a diagram is typed, only the newest try counts. An answer for an earlier one changes nothing on screen. The answer for the newest one counts also if the source is another one by then: a host is seldom faster than the next letter, and without this rule nothing new would be shown until the typing stops.

A table shows its source as soon as it is laid out, so it is `Current` also while an image in it has no size. Its height waits then, and `exact` is false.

Composition is not an input yet ("Open: composition"), so what it does to the float comes with it.

### While the pointer is down

**The update does not take the new inputs,** and that is all: the selections that reveal, the main selection of the previews, the table of the numbers and the states of the images stay those of the last update. What depends on them stays by itself, and what comes into view is laid out with them. The line that stays is still that of the head that the input names, so a drag scrolls around the pointer.

- **The states** of images can change meanwhile, by the host or for another view. So at the press the view notes the ones that its blocks show, O(blocks). One that comes into view and is not among them has its state of now, which is then noted too. Edits by others can bring in ever more images meanwhile, so a noted state goes when the store of images has dropped its entry: there are never more of them than entries.
- **A preview** is not drawn anew, also not when its interval is over, and `next_update` is `None`: the release is an update anyway. If somebody else changes its source or its block, it stays as a picture, `Waiting`. Another width or other settings apply at once, so the previews of the held selection are then made anew.
- **An edit by somebody else** moves the selections by `Document::map`. Text that is put in at an end of one is outside. The table of the numbers goes by the place in the list of formulas, so it is carried over: the formulas of the blocks that stayed keep their numbers, and others have none.
- **New macros** end the hold for the numbers, since every formula is another one then. In `Source` there are none to hold. The update that shows such formulas first makes the table from what is read by then, and that one is held from there.
- **What `prepare` and `advance` find** before the press is only taken if it goes with what is held. After it they work with what is held. In `Pages` heights wait for the release anyway, so those that were found with numbers read before the press are kept, and `advance` goes on with these numbers. Numbers that are read after it enter with the release. Then some blocks can have to be laid out again, although nothing remained before.
- `exact` is false while a new table waits for the release.
- If the way from the last text is too long, for the line that stays or for a selection, the update takes the new inputs. The next one with the pointer down holds what this one showed.

### Tests of R5

- **The parts against a plain second reading** that marks lines one by one until nothing changes, over random texts and selections. Nothing is shown in half, and a paragraph with everything revealed shows its source.
- **Every place** in a revealed block, a table and a cell has a caret and a name that leads back, by the tests of R3 with random selections. The row at a point of a table is found by a plain search over all rows.
- **The columns** against a search for the level by halving.
- **What is on screen equals what a new view shows** after any edits, movements, selections, states of images and settings, if no pointer is down and no preview waits or is dimmed. Some of the edits type at the caret, and some changes come together before one update. Two updates with one stamp show the same, only what is shown is asked for, and a preview is never beside the text area.
- **While the pointer is down,** the view equals a twin that gets the same edits, movements and settings, and nothing of the selections and states since the press. Pages with edits have no equation numbers there, and after an edit nothing is compared any more once a preview waits for the release; both have cases of their own.
- **A companion** equals the same block in `Preview`: its height, and what a `hit` finds at a hundred of its points.
- **The time** against a plain second model over random clocks: at most one try in an interval, `next_update` is later than `now`, and a host that only follows `next_update` sees the last change after one call.
- The sequences B3, B4, "A caret between the cells" and "Image B in the place of image A".
- **Images that others bring in during a press:** 6,400 of them, 16 with each edit. The noted states stay as few as the entries of the store, and the one image that is there all the time keeps its size until the release. Three planted defects are caught (2026-12-26).
- **Negative controls:** a script plants 129 defects one at a time (2026-12-25): in what is source, the tables, the store, what has a preview, its time and its place, the questions, and the pointer. All are caught. At first 22 were not. One stood in a rule that was not needed, which is gone. The others have a case now, and the random tests got wider: they type at the caret, make several changes before one update, and the twin gets edits and settings too.
- `heavy_a_held_view_is_as_before` and `heavy_a_companion_is_the_block_by_itself` are for the acceptance, with 50,000 cases each. **Not run yet.**

## R4: drawing

Written before its code (2026-12-25).

**One layout.** `Layout::paint(&mut DisplayList)` takes the blocks on screen.
It reads the same rows, baselines, cells and pieces as `lines`, `rects` and
`links`. A table contributes the bands on screen. It neither shapes a word
nor reads a formula. A preview uses the shot that the view is showing, also
when it waits for a later one. A float has its own panel, last in the content.

**One list for either painter.** The host keeps a `DisplayList`. Painting
clears its lengths and fills its arrays again. A layer has a sequence of
indices into the runs of glyphs, rectangles, paths and external rectangles.
One run names a face, a weight, synthetic bold and slant, a size and colour
and a stretch of the glyph array. Each glyph has its number in the face and
its origin on screen. The bytes and face index are available without copying
a font. A path names a stretch of the segment array. Coordinates are logical,
from the upper left of the viewport, with y down. The viewport clips both
layers. The host draws an external by its id and rectangle. Only one that
has no size yet gets a placeholder. Blocked and failed objects already have
their text in the layout.

**Ink outside a line (2026-12-26).** A `\smash` can remove height or depth
without hiding the formula, so its ink can be on screen while its line is
not. The rule is short: a formula with a smash is painted whenever its block
is laid out for the frame, and the clip does the rest. In scroll flow that
is every block up to one screen above and below the viewport. On a sheet it
is every formula whose line or table band belongs to that sheet. All this
goes in the order of the text, in one pass, so nothing is painted twice. A
live companion is painted with its block in the same way. Line metrics,
scrolling, hit testing, selections and cursor motion know nothing of it.

**The limit:** in scroll flow, ink that goes further than one screen past
its block is not painted while the block is further away than that. A smash
of ordinary size reaches a few lines, so only a window that is lower than
that can show the limit. On sheets there is none. An index of the measured
ink of all blocks stood here before. It had no such limit, but needed its
own tree, its own invalidation and rules of its own under a press.

**Colours.** `Settings::palette` supplies straight RGBA bytes. A change gives
a new stamp and keeps the layout. A colour written in a formula stays as
written. A partial formula keeps the good ink and gets an error mark. A
dimmed preview uses the opacity of the palette. Paper, panels, highlights
and the table header go behind the host's marks and selection. The host
uses `rects` there, then draws the content, then its caret.

**Raster.** `raster::draw` draws one layer over tightly packed premultiplied
RGBA bytes with tiny-skia. A target says which layer, the dimensions in
pixels and the scale. Invalid dimensions, slice length, scale or resources
are refused before a pixel changes. The glyph store belongs to `Resources`.
`Limits::glyphs` budgets its entries separately from formulas. Zero, the
default, turns retention off. An outline counts its points, verbs and fixed
entry storage, a colour image its bytes and fixed storage. The estimate
leaves out allocator and index overhead, temporary work and the host's
buffers. A large entry can be drawn without being retained.

The list holds one reference to the immutable faces of its `Resources`.
The raster reads outlines in those files with skrifa. Position, colour,
synthetic slant and emboldening enter at draw time. A colour glyph uses
Swash at the requested pixel size rounded up, at most 512 pixels per em
for the intermediate bitmap. The surface still uses the requested scale.
A clip that is smaller than the surface needs one byte per pixel, in one
buffer for all clips of a layer. A new clip costs its own pixels and those
of the one before.
External pixels remain the host's. A host using the raster can supply them
after the selection and before the content, leaving the float on top.

### Tests of R4

- Compare the runs and objects with the measured rows, including text in two
  directions, formula baselines, references and external ids. Change the
  palette without changing a place. Reuse the list after scrolling.
- Check pixels on both sides of the host's selection pass, with clipping
  and scale, on paths and glyphs, in panels and previews. Compare a warm
  store with a cold one and with no store.
- Negative controls include wrong resource identity, invalid targets,
  missing glyphs, bad math and a late external answer.

**Record, 2026-12-25.** The two initial tests failed to compile before R4.
A later control found six separate fills behind one run of inline code.
Decorations now use the same joined spans as `rects`. A strike goes over
the object it crosses. A partially visible line is part of the drawing.
At an antialiased edge a clip mask may add one rounding step to RGB.

All 20 tests in `tests::drawing` passed, including actual paths and pixels,
a two-colour face (a colour layer and an ordinary outline), font replacement,
40 varied pages, clipping, selection order and the negative controls above.
`cargo fmt -p deve-render --check`, host clippy with `--all-targets -- -D warnings`,
`cargo test --locked -p deve-render` (329 unit and seven integration tests)
and the dependency boundary script and its self-test passed. The 15 ignored
tests, portable builds, workspace gates and independent review are pending.
No shell or comparison by eye was run here.

**Ink outside a line, checks, 2026-12-26.** `tests/pages/smash.rs` compares,
for 150 random texts of ordinary formulas with a smash, what a window shows
with that part of a window which shows everything: in scroll flow and on
sheets, in preview and live, while scrolling and with the pointer down. A
second property drags over blocks that are not measured yet, and the ink
moves with the text. Both passed with the index and pass with the rule.
`tests/pages/overhang.rs` keeps the cases by hand and states the limit.
Seven planted defects, such as ink of other sheets, a line painted twice or
only what is on screen, are caught. One of them needed a new case, two
translucent rules in lines of one block. An eighth stood in a rule that was
not needed, which is gone.

**Clips, checks, 2026-12-26 (D139).** `tests/pages/clip.rs` has a painter of
its own, which knows only the text under "Painting" and makes a box of each
glyph, path and image. With it every sheet on screen is, pixel by pixel,
the sheet of `paint_page`, and nothing is painted in a gap: two texts by
hand, one of them on sheets that touch, and 60 random pages in one to three
columns. The built-in painter does the same up to one row of tiny-skia's four rows of samples, since a
sheet lies elsewhere on the surface. The tests failed before. Nine planted
defects are caught, two of them only since a case has a sheet that leaves the
viewport on a larger surface. A clip in the background was not needed.

## D130 checks

2026-12-25, from `ef8589e15`. Three of the six first checks failed.

| Decision | Observation and control |
|---|---|
| 1 | In a line 12 em wider both pairs of `align` moved 6 em. They now move 4 and 8. Three pairs, `align*`, a single pair, `alignat` and `flalign` have their own checks. |
| 2 | `中` and `文` on successive lines gained a blank in `Preview`. The two visible signs now decide, also across markup and variation selectors. The ranges are Script=Han in Unicode 17.0. A hard break, source, live, punctuation and mixed scripts keep their former behaviour. |
| 3 | The first label already won. A second, differently named tag for that key is marked and leaves the reference unchanged. |
| 4 | A tag displayed a later label that a reference to the tag correctly showed as missing. The two now agree. An ordinary reference in the same formula can still see that label. Moving the definition before the tag changes it on release of a held selection. The independent check reads the prefix before each tag. |
| 5 | A trailing empty row already took no number. Giving it a label takes one. A tag shows without taking one. |
| 6 | `multlined` already kept its ink and the mark. Both shove commands have red ink and the mark. An ordinary `multline` has neither. |

`cargo test --locked -p deve-render` passed (336 unit and seven integration
tests), including all seven `d130` tests and the random edits. Crate fmt
and host clippy passed. The 15 ignored tests and the integration gates
remain for acceptance.

**Integration follow-up.** Qwen4-Max checked D130 and the later caret and expansion fixes independently. In the combined reader a last unpaired column still starts a pair. A label on the same row cannot define the value of its own tag, on either side of that tag. A test with distinct keys in cells, tags and `\intertext` now checks their scopes together. The first draft of the test expected both tags after both rows. The drawing code groups the first tag with the rows before the intervening text. The expected order was corrected after checking that grouping. The separate recursive oracle for visual order now draws levels from 0 through 126.

The numeric ranges in `shown::han` matched all 103,351 code points of Script=Han in [Unicode 17.0 Scripts.txt](https://www.unicode.org/Public/17.0.0/ucd/Scripts.txt), SHA-256 `9f5e50d3abaee7d6ce09480f325c706f485ae3240912527e651954d2d6b035bf`, with no additions. The check expanded both sets independently. The combined R6/R7 checkout at `eb02c976c` with these tests passed 373 unit tests and 25 integration tests, crate format and host Clippy. D86 keeps these library checks in the crate. This run did not include the 15 ignored tests.

## R6: pages

Written before its code (2026-12-25). ADR 0021 and the interface under
"Pages" apply in all three modes. The same view can change flows.

**Input.** `Settings::flow` is `Flow::Scroll` or `Flow::Pages(Paper)`.
The host supplies a sheet size, four margins, the number of columns, the
space between sheets and the zoom. Construction refuses an empty text
area, no columns and a nonpositive or nonfinite zoom. `Scroll::Page(n)` in
the scrolling flow gives `NoPages` before anything changes. The count and
the jump are optional fields of `ScrollState`. Pages are numbered from 0.
The size and margins are in logical units before zoom. A gap is measured
on screen. `Paper::new` takes a positive zoom within the range of a
`Length` and counts only whole units of 1/64 in the available height.

**Breaking.** A block contributes the top and source position of each
possible cut, taken from the layout. Cuts lie between visual lines of
paragraphs and code and between bands of a table. A display, a picture
and a companion each stand whole. There is no repeated header. Padding
goes with the adjacent line. The breaker fills a page in order, moving
the next unit to a new page if it does not fit. A unit higher than an
empty page takes that page, scaled to its height. Thus a nonempty input
always advances. Blank space alone cannot force another empty page.

**Reflow.** A second height index counts in units of 1/64 over the text
areas of sheets placed end to end, including the room left over before a
break. A block remembers its cuts and where its parts begin in that index
relative to its own start. The sole input from the preceding block is how
much of a sheet it used, modulo the sheet height. A change starts reflow
at that block. The next unchanged block with the same input ends it, even
if every page number after it changed. A new width discards the layout.
Columns, zoom, gap and pan change only where each sheet stands.
The view keeps the layouts of visible sheets and about one screen on
each side for keyboard movement. If no sheet on screen has a line, it doubles
that distance until some line is not further than that from any point on the
screen, in both directions. What is not laid out is further away, so the nearest
line for a hit is there. It costs at most twice the way from the nearest line to the
far edge of the screen. These are whole rows, also the columns beside the screen, since
the lower row of two depends on every sheet between them. The view finds the
first estimate there by index and fills from it with the new measurements.
Reflow reconciles the provisional cuts before the next lookup.
Each retry consumes at least one estimate. Only the settled window
asks for layouts of measured blocks that have left the screen.

**Work off screen.** Unmeasured blocks have estimates. The table keeps
compact cuts after a block leaves the screen, with the same invalidation
as its height. `advance` finds cuts with heights in portions, kept aside
until `update`. It does not keep the glyphs of the whole document. A page
outside the table gives `NotBroken` until the count is exact. A page
with known breaks can still need blocks to paint it. One `prepare` with
that `Need` supplies those blocks for the same stamp. The page range
uses the source positions at consecutive breaks. A late image, number,
reveal or edit can move breaks on the next update. Preparing several
pages under one stamp retains all of them until that update. An exporter
can update a zero-size view between pages and use the new stamp to
bound the layouts it holds.

**One map.** A part of a block maps its own y interval to one page and
from there to the viewport. The queries, previews and display list use
that map. Inverting it gives the local point for a hit. Vertical movement
keeps x in the unzoomed text area. `paint_page` maps just that page to
its own paper, without the screen arrangement. A pending jump follows its page
through successive estimates while the scroll request is `Keep`. A press
ends it.
A jump arrives when the start is known. An image later on the page
may still move its end, and then `Page::exact` is false. Otherwise an
edit follows the same anchor as in scrolling text, including its column
if the line moves to another sheet. Between two sheets there can be no line on
screen. Then the nearest one is the anchor.

**While the pointer is down: a run of sheets.** What is on screen is a run:
consecutive sheets in whole rows, each a list of its parts, with the place in
the text where it begins and the one where the last ends. An update without the
pointer takes it from the breaks. While the pointer is down the run stays, and
the breaks do not change (2026-12-27; before, pins held single blocks in the
breaks, and blank sheets kept their columns).

- **What is measured waits aside,** by `advance` and on the way. If the breaks
  agree with the run, the count, the scroll state and the stamp stay. `remaining`
  still goes to 0 in both reports, so a loop over it ends. `exact` can be false
  until the release.
- **Scrolling adds sheets at either end** as soon as one is within one screen.
  It comes from the breaks if they agree with the run at that end and all on it
  is measured. Otherwise a lower one is filled from where the run ends, by the
  rule of every sheet, and an upper one from its lower edge: the longest stretch
  of lines before the run that fits. So a sheet is never too full, and an upper
  one is short only where the text begins. Sheets that were passed stay in the
  run, so the way back shows the same.
- **A sheet keeps its column.** The numbers of the sheets before the run are a
  guess then: the first sheet of the text can come earlier or later than thought.
  `content`, `offset` and the count change together, and nothing on screen moves.
  With several columns the first sheet can stand further to the right. No sheet
  is at the places left of it.
- **Columns, zoom, gap and viewport** arrange the run anew and complete its rows.
  Only here a sheet can change its column.
- **Who answers.** What is on a sheet of the run, from the run. If the breaks
  agree with both ends, all else comes from the breaks. Beyond an end where they
  do not, `page(n)` is `NotBroken` and a `caret` stands on that side of the run.
  If that is the upper end, all numbers are guesses, so no page is `exact`.
- **Another text, text area or setting of the layout** cannot use the run, nor
  can a jump to a place outside of it or a movement by two screens or more past
  its first or last row. Such an update is an ordinary one, with the held selections,
  pictures and numbers. It takes what waited aside, and what it shows is held
  from there.
- **No jump is pending.** The press has ended the one that was (D146). A page that
  is asked for is shown where it is by what is known, and its top does not follow
  what is found later. Its jump is reported only if that is exact.
- **At the release** everything flows as if there had been no pointer, around the
  line that stays. If that gives other sheets, some height has waited, and that is
  news.
- **The cost.** A held update looks at the sheets near the screen, and not at the
  rest of the run or of the text. One more sheet takes its lines, and at most
  the blocks that they are in are laid out. Since a window has whole rows, paper
  with very many columns lays out the whole text.

**Tests.** Compare breaks with a plain walk over random heights, including
an over-height first or last line. Compare reflow after edits with a new
layout. Check late sizes, page jumps past the estimate, a held selection,
source ranges, links and carets on both sides of a cut, several columns,
a zoom about a point and the pixels of one page on its own.

**Record, 2026-12-25.** The first two tests failed to compile without the
page queries and jump state. Cases that failed during development and
now pass include a suppressed gap changing an exact range, a hit at a
block boundary, a caret changing column after an edit, and rebreaking
an unchanged block after the deletion of whole sheets. Preparing a page
after a picture changed from 20 to 100 high used to combine the new
picture with the old breaks. It now shows 20 until the next update.
A change of zoom from `1e-20` about a point in a margin exposed an
overflow. Positions now use the bounded conversion of the layout.

All 32 page tests passed. These include the plain splitter, 64 generated
edit sequences against fresh views, a held selection, a zoomed companion,
a tall formula, a diagram, tables, soft wraps, late numbers and a pixel
comparison of a sheet in the viewport and on its own. Crate fmt, host
clippy with `--all-targets -- -D warnings`, `cargo test --locked -p deve-render`
(368 unit and seven integration tests), the dependency check and its
self-test passed. That run excluded 13 heavy checks and two tools.
The later Linux release results are in [R1](#tests-of-r1). No shell, PDF writer or
timing measurements were involved.

**Review, 2026-12-25.** A chain of shrinking estimates on small sheets
exposed repeated walks. In the 320-block example the view laid out 32
blocks once each but made 320 visits in 18 passes and 5,504 placements.
Filling adjacent sheets together takes 64 visits in two passes and 672
placements. These are counts for this input. Changes of anchor or a
disjoint set of columns can still require further passes. A paged caret
now skips the unused lookup in the scrolling index.

**Review, 2026-12-26.** None of the rules for a pressed pointer was there.
A height found by `advance`, a pending jump and a way up over estimates each
moved the text under the pointer. The five tests of `tests/pages/held.rs`
failed before the fix. A property in `pages/breaks.rs` changes random blocks
before the pinned ones. The random edits against fresh views now also begin,
move and end a drag. Thirteen defects were planted one at a time in the pins,
the blank sheets, what waits aside, the jump and the release. Four of them
passed at first, and led to the check that nothing overlaps, a label that is
read last, and an edit after `advance` or under a pending jump. All fail now.

**Second review, 2026-12-27.** Pins could not hold the sheets. With the pointer
down some could still move or get too full, the release changed answers
under an old stamp, and every update went over all pins. The run above replaces
them. Gone are the pins, the blank sheets, the separate windows of columns, the
limit for wide rows, the flag that said whether numbers were held, and the pending
jump that waited for the release: by D146 a press ends it. The jump has moved from
the sheets to the view, so another text area does not lose it.

The code has grown. The files concerned had 4,023 lines without their tests and
have 4,715, or 3,133 and 3,628 without comments and blank lines. `run.rs` has 392
of them, `sheets.rs` grew by 122, `view/paged.rs` by 148 and `view.rs` by 43.
`breaks.rs` shrank by 5 and `view/press.rs` by 11. The breaks know nothing of
the pointer any more.

`tests/pages/run.rs` has five properties of random texts, papers, movements,
sizes and edits, most of them against a view that never saw a pointer:

- Between the sheets of a run no line is missing or there twice, none is divided,
  and none leaves its sheet, by its lower edge too. Each sheet is full from one of
  its ends, but for the first and the last of the text. Each `page` that is known
  ends where the next one begins.
- What was held is still held after every movement by less than two screens, with
  its column, and the lines on screen move together, as far as was asked.
- After the release the line that stays is where it was, and all sheets are those
  of a new view, also each that was `exact` before.
- If all was laid out before the press, sheets, lines and places are those of the
  same movements without a pointer, up to the rounding of each update to 1/64. If
  that lets another line at the edge stay, the comparison ends there.
- Two answers that differ have two stamps.

A longer movement has no line that is on screen before and after it. So the second
property says nothing about it. In `pages/run.rs` two more compare a sheet that is
filled from above with the breaks, and one that is filled from below with a plain
search for the longest stretch. The work of a
`Keep` without news is counted, not timed: after a drag over more than 900
sheets it reads only those near the screen. The test of pins in `breaks.rs` is
gone with them. The sequences of the review are cases in `tests/pages/held.rs`.

The properties found three faults of this change. A movement by less than two
screens could end in the gap behind the run and leave it. With only blank paper
on screen the release kept the offset, although the content above it became
another one. So the nearest line is the anchor there. And a blank line behind a
full sheet, or behind another block that shows nothing, was not where the breaks
have it. A scroll to it went to another place with the pointer down.

Beyond the 200 cases of a normal run, 20,000 of each of the five properties passed
once in the development profile (seeds `0x6a_0070` to `0x6a_0074`, each plus 13).
The heavy versions, with 50,000 each, have not run.

Of 40 planted defects, tests catch 38. One more never ends: if the start of the
text is not known as such, the run looks for a sheet above it for ever. What ends
this loop is that a climb without a line says that the text begins. The last one
cannot be seen. `Sheets::change` lets the run go, but no path of any test comes
there with a run: with an assertion in its place all tests pass. It stays as a
guard. That was before a press ended a pending jump. Four defects in that rule
are all caught. The property of the release has no exception for a jump any more,
and it and the one of the stamps passed another 20,000 cases (seeds plus 17).

The first round had more survivors. They led to the fourth property, to two checks
(no gap between known pages, and without a pointer the run is what is near the
screen), to seven cases, and to the removal of rules that nothing needed: the
offset that was carried along when a sheet came in above, and two notes of news.

**Third review, 2026-12-27.** A static review of the renderer with the editor had
nine findings and two notes. All of them hold, and each finding has a test that failed
on `5ec2e64aa`. The one for 7 has another scene since then (below).

| | What was wrong | Now |
|---|---|---|
| 1 | Where no sheet on screen has a line, a hit went to the line that is nearest in height, however far away at the side | The distance counts in both directions, for the hit and for what is laid out |
| 2 | The line that stays was the one with the next place for a caret. In the text in place of a long image that can be many rows below, so each scroll with the pointer down brought in more sheets and went further | It is the row that is seen, named by how many rows it is above that place |
| 3 | A press as the first update, or together with another text that cannot be followed, left a jump pending | The pointer alone ends it, whether something is held or not |
| 4 | A pending jump was lost in the flow `Scroll`. The test demanded that, against the contract above | It waits. The test was wrong too |
| 5 | A movement to the space between two paragraphs showed the space, and the caret stood outside of the screen | It goes to where the caret stands |
| 6 | An `\end` out of a macro is not seen ahead, so each `\begin` read all that was left | A limit for what a formula reads ahead in total ("R2") |
| 7 | Each sheet looked at all lines of its block to find the nearest one | It looks at its own rows |
| 8 | `Report::wanted` came from a walk over the pictures of all open texts | They are kept by text |
| 9 | On paper narrower than a letter the panel of code, selections, links and carets went over its edge | They end there, links of formulas too |

The two notes: a formula could define `\deve@open` and make every `\intertext` copy
it. The names of these notes have a blank now, and that handler copies nothing. And
the test that a definition is read only as far as needed counted the reads of the
comparison, not those of its caller. It now asks `is_defined` itself.

Tests are in `held.rs`, `jumps.rs`, `nearest.rs` and `clip.rs` of `tests/pages/`, in
`externals.rs` and in `math/macros.rs`. Two are properties: a hit against all lines
of a view that shows every sheet, and the caret on screen after each movement to a
place. Two older tests in `held.rs` had expected the line that is nearest in height.
The work in 6, 7 and 8 is counted, not timed.

Of 31 planted defects 23 were caught at once. Seven more have a case since then. For
one, a filter of parts of a selection that are beside the sheet, no case could be
found, and the filter is gone. The test of 7 was among the seven: after the repair of
1 its scene no longer came to the search. Its new scene, between two rows of 400
sheets, was checked against the old way to search, planted in the new code.

20,000 cases of each property here and of the five in `tests/pages/run.rs` passed
once in the development profile (seeds plus 1 and plus 23). An earlier run of them
found a caret at -0.000002, so the test allows 0.01 at the left edge. The heavy
versions have not run, and nothing of this has run on Linux.

**`heavy_answers`, 2026-12-27.** With these repairs merged (`5161f5b35`) 17 of the 18
heavy library checks passed in release on macOS, by the report of the session that
merges. `heavy_answers` failed. What it says of a U+FFFC came with `cc7814189`, after
the last heavy run (`39e691bb9`), so this was its first one in 150,000 cases. Other
seeds found two more cases.

| Case | Wrong | Now |
|---|---|---|
| A U+FFFC at the end of a diagram that cannot be drawn | The code: `beside` named the diagram, so the word step took the character for an object. A committed test had asked for that, against the rule for the object of a U+FFFC | `beside` has no object there, and `hit` has it as before. The test of all answers was wrong too where the character is the whole source, or stands in the text in place of an image |
| A U+2069 in the text of an image that is not shown, among Hebrew | The code: it ended the isolation, and what follows the image stood among its words | Signs for the direction are left out of that text |
| A blank of no width at the end of a row | The test: it compared sums of widths exactly, and they were 0.000001 apart | It allows 0.01 |

Each has a test that failed before. All 15 planted defects were caught. On `162a1c156`
eight runs of 150,000 cases passed in release on macOS: the seed of the suite, the
seeds `0x6a1041`, `0x6a1042`, `0x6a1044` and `0x6a1045`, and three (`0x6a1043`,
`0x6a1046`, `0x6a1047`) with five more pieces in the random pages, diagrams and images
with these signs. Those pieces are not in the suite. The other heavy checks have not
run on this code, and nothing of it has run on Linux.

An independent walk checks page ownership and source ranges with
positive gaps, insertions and reversals. A grid is built only for a
positive column count. Its first cell has a row even when empty. A
missing last cell may have none. Whole-table reveal has no main grid
and can put its companion on a sheet with an empty source range.
Checks include these cases, column windows, the largest paper and
zoom, and image requests and retained layouts without a viewport.

After review, crate fmt, host clippy for all targets and 50 tests passed
(40 for pages, ten for queries). The [R1 record](#tests-of-r1) reports
the subsequent full crate and heavy checks. Integrated phase gates remain open.

## R7

R7 follows R3 and covers the gate cases of ADR 0022 ("Delimiter conversion", "Edits").

### R7. Plans for syntax commands

The host names places in the current text, in UTF-8 bytes. A range is half
open and its endpoints must be character boundaries. These calls borrow a
document and never change it.

```rust
impl Document {
    fn set_checked(&self, marker: Range<usize>, checked: bool) -> Result<Plan, SyntaxError>;
    fn convert_delimiters(&self, scope: Option<Range<usize>>) -> Result<Plan, SyntaxError>;
    fn convert_delimiters_with(&self, scope: Option<Range<usize>>, macros: &str)
        -> Result<Plan, SyntaxError>;
    fn list_enter(&self, at: usize, action: ListAction) -> Result<Plan, SyntaxError>;
}
impl Plan {
    fn document(&self) -> &DocumentId;
    fn revision(&self) -> TextRevision;
    fn skipped(&self) -> &[Skipped];
    fn edits<'a>(&'a self, doc: &Document) -> Result<Vec<Edit<'a>>, Stale>;
}
enum ListAction { Continue, Exit }
struct Skipped { range: Range<usize>, reason: SkipReason }
enum SkipReason { Partial, UnsafeJoin, Delimiter }
enum SyntaxError { Range, NotTask, NotItem, NonIdempotent }
```

- A plan owns the replacements. The edit strings borrow the plan alone, so
  the host can pass them to `Document::edit` after the identity and revision
  check. Another document wins over another revision. An empty edit list
  needs no edit, undo entry or new revision. The host decides where to put
  the caret and checks the ledger base separately.
- A task uses exactly the `Object.range` of a parsed task box, including
  when the box is the only content and is followed by whitespace. Its target
  changes just the byte inside the brackets. A checked `[X]` stays upper
  case when the target is true. Plain brackets and overlaps such as `[xx]`
  are refused.
- A conversion takes the whole document for `None`. An explicit range,
  even an empty one, never expands. Skips refer to the original bytes.
  A join can be unsafe even where a delimiter change alone succeeds.
  A second conversion of the mapped selection must give no edits. Otherwise
  the entire command returns `NonIdempotent`, with no applicable plan.
  `macros` is `Settings::macros`, since a join depends on what the commands
  of a formula mean. A host that leaves it out gets no join of a formula with
  a command.
- Structural Enter has two actions. `Continue` puts a line break and the
  next marker at the named gap, each time anew. An Enter is a click and no
  target state, and "two real clicks are two intents" (ADR 0022); that a
  retried request lands once is the ledger's work (A1). `Exit` clears an
  empty item, with no work on an already empty line. The editor chooses
  the action. In particular no rule here decides whether an empty item came
  from a toolbar, what a key does in a quote, or how a plain Enter works.
  The byte examples are ADR 0022 §2 and `RENDER-RICH-003`.

**List positions.** The command handles an item that opens on its own
line, including an indented one. It uses the document's block path and
task mark. Continue inserts the first separator of the base (LF if none),
the written indent and marker, with an unchecked box for a task. An ordered
item gets the number after the one that is written in the item of the caret,
with its leading zeros. Nothing below is renumbered, since the preview counts
by itself. A marker has at most nine digits, so 999999999 is repeated. Exit drops
the prefix of an empty item, refusing one with a continuation. If that
would fuse a preceding CR with a surviving LF, a single LF completes the
CR to keep two breaks. Reissuing Exit at the resulting gap is a no-op,
also when clearing the first line leaves just the original BOM.
Ordinary Enter, Tab, moves, formatting and proposed key bindings are
outside this list operation.

**Delimiter conversion.** Read math spans from the document's R1 parse.
The raw bytes decide whether a span has `\(` and `\)`, `\[` and `\]`, or
another spelling. Use the display flag and the actual TeX of each span
for the comparison, including in tables, lists and references. There is
no new inline parser.

1. **Find possible seams.** A line of just `=`, with optional ASCII spaces
   and tabs, needs a non-empty line on both sides. Look in paragraphs and
   level-one headings, with the preceding line in the same block except
   for consecutive equals. In particular an ATX heading followed by a new
   paragraph beginning with `=` is no invitation to join. Consider all
   three line endings. A shared seam is one deletion. Each deletion ends
   before or starts after the `=` itself.
2. **Establish a formula.** A setext underline can split the formula, so
   try the deletions in a scratch document first. Lift each R1 math span
   over the deleted bytes to its original extent. For each deletion keep
   its old end and its new position. Their difference is the cumulative
   length removed through that deletion. A deletion at the start is
   before the span and one at the end is after it. Only a complete
   selected formula with the original delimiters can own the seams.
   Recognized dollar formulas keep their bytes. A `$$` pair split by an
   underline can be restored (D24). Code forms and fences stay as written.
3. **Join rule.** A join is made only where the spaces and line breaks at
   its seams mean nothing ("When a join is safe"). If only some seams
   qualify, read just that result again. Each set of seams must still
   belong to the same formula. An unsafe join is reported even if R1 could
   already read the original delimiters and the next step can change them.
4. **Replace and check.** Try the new delimiters together in context.
   Require a math span at the exact mapped range with identical TeX and
   display flag. The new dollars of a formula that fails can take those of
   the next ones, as in `\(x\)2\(y\)`. So withdraw only the first failure of
   each block, with its seams, and try the others again until none fails.
   A second run would begin with the same trial and withdraw the same ones.
   After 64 rounds all that still fail are withdrawn together. Conflicting
   extents, and a failure after that, refuse the command. Reuse the checked
   text for the second pass over the mapped scope. A nonempty result from
   that pass refuses the whole original command, including unrelated
   successes.

**When a join is safe.** TeX reads a line break as a space, and in math mode
a space does nothing. There are three exceptions, and a rule keeps out each:

| A space matters | The rule |
|---|---|
| In text: `\text{…}`, the cells of some environments | A seam lies outside of all braces and environments |
| To a command that reads what follows by itself: `\verb`, a definition, a command defined with a delimiter | Every command and environment of the formula is in a list that we vouch for (`syntax/convert/spaces.rs`): signs, relations, operators, functions, `\frac`, `\sqrt`, accents, fonts, `\text`, delimiters and their sizes, and the usual matrices. They skip spaces before an argument, and nothing that they do depends on one |
| As the end or a part of a token: a control space, a comment, an accent that joins the `=` before it | No token reaches into a seam. The formula has no comment and no character of U+0300 to U+036F. The end of a command is no matter, since `=` is no letter |

- `\\` and `&` are allowed only inside of braces or an environment.
- **The user's macros win.** A command or environment that `Settings::macros`
  mentions counts as unlisted, also if it is only used there: whether it is
  defined there cannot be told without running them. So with
  `\newcommand{\R}{\mathbb{R}}` no formula that has `\mathbb` is joined.
- **A limit.** A listed command can stand for others in TeX, as `\iff` does
  for `\Longleftrightarrow`. If the macros give one of these a parameter that
  ends at a space, the join does not see it.

The ordinary case of changing delimiters with no seams or failures needs
one new R1 parse for the batch. Each of the two passes takes at most two
parses for joins. For replacements it takes one more than there are failures
in the worst block, and at most 66, independent of formula count.
Scratch texts and parses can span the entire document even for a selection.
Apart from parsing, work is linear in the bytes plus binary searches on
the ordered blocks, seams and math spans and a sort of the skips. Scratch
space is linear in the bytes and R1 output. The editor model and the ledger
still have to check the base before one submission of the edits.

**Checks on 2026-12-25.** The public tests in
`tests/syntax.rs` use another document at the same revision, an intervening
edit or reset, a false positive in code and an upper-case X as controls.
They check both steps of `RENDER-RICH-003`, including a preceding heading,
and the bytes around a split, a CR next to an LF and a nested item.
`tests/conversion.rs` compares the exact replacements in the base and
the resulting bytes for the ADR examples. One case failed first because
a heading starting with `#` and the following paragraph were joined.
The same-block check above fixes it. Also checked are code math with
the right extent but different content, shared seams, skips beside a
success, both rejection samples and 512 generated fragment sequences
with a fixed seed, each with a selection and without one.
The first 18 public tests passed with
`cargo test --locked -p deve-render --lib --test syntax --test conversion`
(336 library tests passed and 15 heavy ones were left out).
`cargo clippy --locked -p deve-render --lib --test syntax --test conversion -- -D warnings`
passed too. Six independent defects were planted and all six failed
their named tests. They allowed an old revision, rewrote the entire task
box, repeated a list prefix, joined inside a text argument, ignored
changed TeX, or accepted a failed second pass. The restored sources
matched the originals before the test run.

**Enter, 2026-12-26.** Until the review `Continue` gave no edit where the
same marker already followed, so Enter in the middle of a list did nothing.
`every_enter_makes_an_item_also_above_one_with_the_same_marker` failed on
that code. So the third of the six defects above is now the rule.
Since the same day an ordered item counts on, where it copied the number
before.

**Conversion, 2026-12-26.** `spaces/tests.rs` lays out 400 random formulas with
a seam before and after the join. They are made from the table of the rule
itself, and the seam also stands behind a command that wants an argument,
behind `^`, `_`, `\dots` and a prime. The layouts are equal. Every command
of the table is drawn without a mark. For five of the 26 refused joins the
layouts do differ. No text of up to seven of the pieces `\(x\)`, `\[b\]`,
`2`, `$`, a backtick and an empty line is refused as a whole any more
(335,923 texts, run once; the test keeps those of up to five). Before,
`\(x\)2\(y\)` left both formulas, and ten of the texts of five pieces were
refused.
All 24 planted defects are caught, two of them only since a case was added.

**Task box follow-up, same day.** Two failures were reproduced. A marker
at EOF admitted a check, and a legal empty task with a trailing space
had no object in Live. `src/source/tests/dialect.rs` checks the bracket text,
the ordinary item, the task range for each separator, and comrak alone
as a control. `src/tests/shown.rs` takes the range of the actual Live
and Preview object through `set_checked`, including before another item
and above a nested list. `tests/syntax.rs` checks refusal at EOF and
the one-byte change with a separator. The rule is in R1 alone.

After both repairs, 338 library tests and 26 integration tests passed,
including 19 public syntax and conversion tests. This run excluded
13 heavy checks and two tools. Clippy and formatting passed for this package.

```bash
cargo test --locked -p deve-render --lib --test syntax --test conversion --test document --test no_ambient_state --no-fail-fast
cargo clippy --locked -p deve-render --lib --tests -- -D warnings
cargo fmt -p deve-render --check
```

Exact edit ranges show that body characters outside the seams are untouched.
The [editor and Unix host test](6a-editor.md#the-editor-and-the-unix-host)
also converts four delimiters in one intent while another connection adds a
prefix. It checks the original author's runs, the eight receipt operations,
undo, redo and the reopened heads. It uses explicit splices. Editor backup
and restoring a selection after process death remain open. The renderer
change adds no UI policy or acceptance row (D86).

## L1: a line outside of a document

Built 2026-12-27 on `3a6e00d99`. The interface is [above](#a-line-outside-of-a-document).

**Why not a `Document`.** A document of one line in source mode, with its view, holds about ten times as much, and cannot do it. It breaks a line that is too wide and has no ellipsis, shows a line break as a second line, and takes its type and colour from a whole `Settings`.

| Text | `Document` and `View` | `Label` |
|---|---:|---:|
| 5 letters | 5,033 bytes | 168 bytes |
| 22 letters | 6,024 bytes | 576 bytes |
| 48 letters | 7,356 bytes | 1,200 bytes |

The left column is what an allocator counted for each of 100 of them with shared `Resources`, together with the 2,800 bytes of the two values. The right one is 48 bytes and 24 for each sign, on a 64-bit machine. Neither has the outlines, which are in the store of `Resources` once for all. So the 40 names on screen hold about 23 KB. That was all that was measured (D68).

**How it is cut.** All of the text is shaped once, and the levels of direction are those of all of it, as when a paragraph is broken into rows (UAX 9). As many clusters are kept from its start as have room with the ellipsis behind them. The ellipsis has the level of the paragraph. No cluster has a lower one, so it stands at the outer end, and the two parts need no common order. The rest is not shaped a second time: an Arabic letter at the cut keeps the form that joins the next one, and the widths that were compared are those that are drawn.

**No ellipsis in the middle.** The inventory asks for one at the end, with the full text on hover ("侧栏、标签、菜单超长时省略并悬停显示全文", and `DW-english-windows.png`: "External change candi…"), and the spec of the shell names no other.

### Tests of L1

- `tests/label.rs`: against a document, 300 random names (Latin, Chinese, Hebrew, marks, ligatures, pictures, signs for the direction, tabs, characters that no font has) have the glyphs of the paragraph with the same text, each within 0.01 of its place, in preview and in source. Four texts have the same pixels at two scales. By hand: sizes, cuts, both directions, each kind of line break, family and weight, both signs with the built-in fonts alone, targets that are refused, places as far as `f32::MAX`, bytes. For 300 random texts and widths: never wider than asked, the start of the whole with the ellipsis behind it, whole in its natural width.
- `text/tests.rs`: for 600 random texts the row ends between two clusters, as late as the ellipsis allows, by a second way to find that place.
- **Record, 2026-12-27.** 25 planted defects in the cut, the text, the type and the painter are all caught. The two properties of the cut also passed with four seeds of 20,000 cases each. The first of these runs failed, by one assertion of the test and not by the code: a mark that its font lacks is a box, and stands out to the left of the blank before it, as in a document. A picture with the fonts of macOS (SF, PingFang SC, Menlo, Apple Color Emoji, SF Hebrew and Arabic) was looked at by the author, for ten names in three widths. It is not kept.

### Review of L1

Codex read the patch on 2026-12-27 without a run, and found five blockers and four smaller faults. By D149 none held the merge up: a name has at most 255 bytes. A title or a line of a document has no such limit. Seven were reproduced first, on `dcae3bf30`. B3, which needs a text of 1.4 GB, and the one on `scale.round()` were confirmed by reading. None was refused.

| Finding | Seen before | Now |
|---|---|---|
| **B1.** Marks that no face has take n² steps | Documents too: a line with 160,000 times `a` and U+1AB0 took 25 s, and four times the text took 16 times as long | 0.4 s, and four times the text takes four times as long. Less than 8 KiB are shaped at once. The graphemes of a stretch are found with a cursor |
| B1, found while testing | The same in one grapheme, such as U+0600 with 40,000 times U+0605, which an Arabic font can lack: 2 s | A grapheme over 4 KiB is one box |
| **B2.** Blanks at the end | 1,000 boxes for U+3000 in a width of 0. 25 MB for 1 MiB of spaces | They are left away before the text is shaped. A blank that no font has draws no box, in documents too |
| **B3.** Offsets past `u32` | `at + 3` past the end of `u32`, and then a wrong offset | The text with its signs is counted first, and refused as in a document |
| **B4.** A cut label wider than asked | 63,997.6 reported, and a letter at 64,009.9 | Widths are added in `f64`, in documents too |
| **B5.** `↩` taken into an emoji | One box for both | U+200B on both sides of it |
| A tab stop that does not move | From the third on no tab had a width, at a size of 12.4 | The next stop, in documents too |
| The same, found while testing | A tab before a comma or a mark had no width | It has one |
| A scale of `f32::MAX` | `Ok`, and nothing drawn | `Error::Scale` over 2¹⁰⁰, for documents too |
| The natural width can be no `Length` | 67,584 | The text above says so |
| `scale.round()` would pass all tests | Only whole scales were drawn | The pixels are compared at 1.25 and 1.5 too. The paragraphs also begin with a Hebrew letter, and boxes are compared by their outline |

**The times are of one Mac with the formula fonts alone.** cosmic-text still asks each face for such a mark, so the number of faces is a factor: 1.3 s with seven fonts of macOS, and 0.12 ms for each mark with all of its 757 faces, which would be 19 s for this line. **What would end that** is to forbid the search. cosmic-text has a trait for it, `Fallback`, but it names a type of `unicode-script` that cosmic-text does not export. That crate is in the tree already, so it would be a line in `Cargo.toml`. It is a new dependency of this crate, so it was not added. The cost would be a letter with an accent of its own that only another font has as one sign, such as é: it would be e with a box. No test measures time: `the_search_for_missing_marks_grows_with_the_text` counts the bytes that are shaped together.

**Record, 2026-12-27, on `2a7e19782`.** 505 library tests and the 32 in `tests/` pass on macOS. Clippy is clean for the host and for Linux, and so are the documentation, the boundary script, the checks for wasm32 and iOS, and `lint` of the matrix. The 12 heavy tests that lay text out passed in release, once each: numbers, pages (5), pointer, preview, query, reveal, view (2). The other heavy tests read source, formulas or displayed text, and nothing of that changed.

21 defects were planted, one at a time. 20 are caught, two of these properly only after a test was made stricter: no tab had ended beside its stop, and a mark after `↩` was compared by the text of the constant alone. The last one is no defect: the cursor may begin at the second grapheme of a stretch, since the first is never looked for.

The 25 defects of L1 were planted again, since some of its tests have changed, and are still caught. The two properties of the cut passed with two seeds of 20,000 cases each. These results are for the code at that commit, not for each of the three before it.

**Left:** a label that is not cut keeps a glyph for each character without a width, such as U+200B. A text of many of them takes 24 bytes for each and shows nothing. Each line break has two.

Not run: the workspace gates, the tests on Linux, a text of 4 GiB.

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

## Decided by the owner

D127 (2026-12-25) answered the ten questions of this item, all but one as recommended here. In short, and where each stands above:

| | Decided |
|---|---|
| Libraries | comrak 1.4.0, if the counts of ADR 0022 hold unchanged (they do, "Tests of R1"); RaTeX 0.1.16 without `mhchem`; the five direct dependencies under "Dependencies" that no ADR names |
| Test texts | The specification of CommonMark 0.31.2 and 23 examples of GFM lie under `tests/fixtures/`, each with its source and licence (CC BY-SA 4.0), and are in no binary that ships. The first is the unchanged file of npm `commonmark-spec` 0.31.2, SHA-256 `257c41ad…4b80`. The examples are byte for byte those of `test/spec.txt` of github/cmark-gfm at tag 0.29.0.gfm.13 |
| Line breaks inside a paragraph | Visible in `Live`, flowing together in `Preview` and in the export. So the live paged view can have other page numbers than the export; the paged preview has the same |
| Equation numbers | Through the document, read in portions, empty until they are known, and the report says so |
| **References between formulas** | **Part of 6a.** This item had proposed to leave them out ("Numbers, labels and references") |
| Other gaps in math | As listed below |
| Fonts | Only the formula fonts ship with the desktop and mobile clients (0.55 MB, OFL), and text uses the system's. So two devices can break pages differently. The browser's fonts are decided with O2 |
| Not offered now | Newer source while a parse or a formula is late; measurements of glyphs from a host |
| "While the caret is inside" | For previews: the whole main selection is inside. For tables D84 stays |

**The questions of R5 and the clip (2026-12-26).** Four are D139, the others were settled as they are built, in the review of the renderer. None is open.

| Question | Settled | By |
|---|---|---|
| A table that is too wide | Its widest columns get narrower and their text wraps. Nothing scrolls sideways | D139 |
| A caret after the last `\|` of a row, or in the delimiter row | The whole table is source | D139 |
| A formula that is partly wrong while it is typed | The new preview, with the wrong part in red, and not the last correct picture | D139 |
| Ink of one sheet on another | Never. The display list has the clip of each sheet | D139 |
| The look of a table | A bold header, rows of text on one baseline, the padding of code at the sides and half of it above and below | Review |
| The blanks in a cell that is source | All of them are shown. Those before the text hang in the padding | Review |
| Where revealed markers stand | They hang in the indentation, so the text does not move | Review |
| A blocked image | Its alternative text and, faint, its address | Review |
| A failed image or diagram | Its source, marked as an error. An image's is cut after 256 characters | Review |
| `![]()` and an empty Mermaid fence | Nothing, and code | Review |
| A formula in an alternative text | No number, no label, no preview | Review |
| Where a preview of a display formula stands | Below the last line of its source. In a cell of a table it floats | Review |
| A preview of a table while an image in it has no size | `Current`. Its height waits | Review |
| A blocked diagram | No preview, and the last picture is dropped | Review |
| An answer for the newest try of a diagram when the source is newer still | It is shown | Review |
| A new width, new settings, a pane that was hidden | Previews begin anew | Review |
| The interval of previews | 100 ms until the trial of 6a | Review |
| The pointer is down | No preview is drawn anew. Text put in at an end of the held selection is outside | Review |

**Gaps in math.** No fork of RaTeX and no patch to it is needed for the corpus. What is left:

- **`align` with two or more pairs of columns** spreads over the line (D130). There are equal spaces at both ends and between the pairs in the width left by the equation numbers. `flalign` has those spaces only between pairs.
- **`\shoveleft` and `\shoveright`** are unknown commands, so they are red. `multlined` is drawn as `gathered`, with the mark. D130 keeps these limits.
- **`@{…}`, `[t]` and `[b]` of arrays, `\cfrac[l]`, the thickness of `\overbracket`** are ignored, with the mark; `\cline`, `\multicolumn` and `\smashoperator` are approximated, with the mark. They stay so.
- **The commands of `physics`** are built in with the meaning of that package: `\dv`, `\pdv`, `\dd`, `\qty`, `\abs`, `\norm`, `\order`, `\ev`, `\comm`, `\bra`, `\ket`, `\braket`, `\grad`. A definition of the user replaces them. Only what the owner uses is added.
- **`tikzcd`** and a macro file for each repository are not in 6a. `Settings::macros` already takes such a file's text.
- **The hollow 1** of `\mathbb{1}`, `\mathbbm{1}` and `\mathds{1}` is an outline drawn for this crate, since no built-in font has it.
