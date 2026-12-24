//! From comrak's tree to blocks.
//!
//! **Postcondition:** the blocks handed out are in order and cover the text,
//! every line in exactly one of them. A block whose mapping cannot be proved
//! is handed out as [`Kind::Source`] and counted.

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

use comrak::{
    Node,
    arena_tree::NodeEdge,
    nodes::{
        ListDelimType, ListType, NodeCodeBlock, NodeLink, NodeValue, Sourcepos, TableAlignment,
    },
};

use super::{
    align::{self, Piece, Spelling},
    dialect::{self, LineStart, Source},
    entity::Entities,
    model::{
        Alert, Align, Body, Break, Container, Fence, Kind, Mark, MarkKind, Span, Str, What, Within,
    },
};

/// The mapping of a block does not agree with comrak.
struct Fault;
type Checked = Result<(), Fault>;

/// Receives a block: its range in the text, and what is in it.
pub(crate) type Sink<'a> = dyn FnMut(Range<usize>, &Body) + 'a;

/// Buffers that live from one parse to the next.
#[derive(Default)]
pub(crate) struct Scratch {
    body: Option<Body>,
    pieces: Vec<Piece>,
    rows: Vec<Row>,
    entities: Entities,
}

/// One line of verbatim content.
struct Row {
    /// Where the content starts and ends in the text.
    range: Range<usize>,
    /// Columns left of a tab that the indentation took a part of.
    tab: u8,
    /// The start of the next line.
    next: usize,
}

/// A container on the way from the root to the current node.
struct Open {
    kind: OpenKind,
    /// A block has been handed out in it.
    used: bool,
}

enum OpenKind {
    Quote(Option<Alert>),
    Item {
        opens_list: bool,
        number: Option<(u32, u8)>,
        tight: bool,
        /// Whether it is checked, and where the character between its
        /// brackets is.
        task: Option<(bool, usize)>,
    },
    Footnote(String),
}

struct List {
    kind: ListType,
    delimiter: u8,
    tight: bool,
    next: u32,
    fresh: bool,
}

struct Extract<'a, 'n> {
    src: Source<'a>,
    root: Node<'n>,
    body: Body,
    /// The start of the current block in the text.
    base: usize,
    /// The end of the last span.
    cursor: usize,
    path: Vec<Open>,
    lists: Vec<List>,
    /// The first line that is in no block yet.
    next: usize,
    pieces: Vec<Piece>,
    rows: Vec<Row>,
    entities: &'a mut Entities,
    footnotes: HashSet<String>,
    /// The number of every footnote with a reference. Read when the first
    /// definition is met.
    numbers: Option<HashMap<String, u32>>,
    faults: u32,
    sink: &'a mut Sink<'a>,
}

/// Hands out the blocks of `root`. Returns how many of them failed their check.
/// O(bytes + nodes), times the depth of the containers.
pub(crate) fn blocks<'a>(
    root: Node<'_>,
    src: Source<'a>,
    scratch: &'a mut Scratch,
    sink: &'a mut Sink<'a>,
) -> u32 {
    let mut body = scratch.body.take().unwrap_or_else(Body::new);
    body.clear();
    let mut extract = Extract {
        src,
        root,
        body,
        base: 0,
        cursor: 0,
        path: Vec::new(),
        lists: Vec::new(),
        next: 0,
        pieces: std::mem::take(&mut scratch.pieces),
        rows: std::mem::take(&mut scratch.rows),
        entities: &mut scratch.entities,
        footnotes: HashSet::new(),
        numbers: None,
        faults: 0,
        sink,
    };
    extract.front_matter();
    extract.tree();
    extract.gap(src.lines.count());
    let Extract {
        body,
        pieces,
        rows,
        faults,
        ..
    } = extract;
    scratch.body = Some(body);
    scratch.pieces = pieces;
    scratch.rows = rows;
    faults
}

impl Extract<'_, '_> {
    // ---- Containers ----

    fn tree(&mut self) {
        let mut done: Option<Node<'_>> = None;
        for edge in self.root.traverse() {
            match (edge, done) {
                (NodeEdge::End(node), Some(d)) if node.same_node(d) => done = None,
                (_, Some(_)) => {}
                (NodeEdge::Start(node), None) => {
                    if !self.enter(node) {
                        done = Some(node);
                    }
                }
                (NodeEdge::End(node), None) => self.leave(node),
            }
        }
    }

    /// The first line of a node, and the line after its last one.
    fn lines_of(&self, at: Sourcepos) -> Range<usize> {
        let front = self.src.front;
        at.start.line.saturating_sub(1) + front..at.end.line + front
    }

    /// Whether the children are to be visited.
    fn enter(&mut self, node: Node<'_>) -> bool {
        let data = node.data();
        let lines = self.lines_of(data.sourcepos);
        let kind = match &data.value {
            NodeValue::Document => return true,
            NodeValue::List(list) => {
                self.lists.push(List {
                    kind: list.list_type,
                    delimiter: match list.delimiter {
                        ListDelimType::Period => b'.',
                        ListDelimType::Paren => b')',
                    },
                    tight: list.tight,
                    next: list.start as u32,
                    fresh: true,
                });
                return true;
            }
            NodeValue::BlockQuote => {
                let alert = if self.path.is_empty() {
                    self.alert(node)
                } else {
                    None
                };
                OpenKind::Quote(alert)
            }
            NodeValue::Item(_) => self.item(None),
            NodeValue::TaskItem(task) => {
                let symbol = self.src.range(task.symbol_sourcepos).map(|r| r.start);
                self.item(symbol.map(|at| (task.symbol.is_some(), at)))
            }
            NodeValue::FootnoteDefinition(note) => {
                if !self.footnotes.insert(note.name.to_lowercase()) {
                    // The first definition of a label wins; this is a later one.
                    self.gap(lines.start);
                    self.source(lines);
                    return false;
                }
                OpenKind::Footnote(note.name.clone())
            }
            _ => {
                self.gap(lines.start);
                self.leaf(node, lines);
                return false;
            }
        };
        self.gap(lines.start);
        self.path.push(Open { kind, used: false });
        true
    }

    fn leave(&mut self, node: Node<'_>) {
        let data = node.data();
        match &data.value {
            NodeValue::List(_) => {
                self.lists.pop();
            }
            NodeValue::BlockQuote
            | NodeValue::Item(_)
            | NodeValue::TaskItem(_)
            | NodeValue::FootnoteDefinition(_) => {
                self.gap(self.lines_of(data.sourcepos).end);
                self.path.pop();
            }
            _ => {}
        }
    }

    fn item(&mut self, task: Option<(bool, usize)>) -> OpenKind {
        let Some(list) = self.lists.last_mut() else {
            return OpenKind::Quote(None);
        };
        let number = match list.kind {
            ListType::Bullet => None,
            ListType::Ordered => Some((list.next, list.delimiter)),
        };
        list.next = list.next.saturating_add(1);
        OpenKind::Item {
            opens_list: std::mem::take(&mut list.fresh),
            number,
            tight: list.tight,
            task,
        }
    }

    /// The type of the alert that this top-level quote is: the first line of
    /// its first paragraph is a marker and nothing else.
    fn alert(&self, quote: Node<'_>) -> Option<Alert> {
        let first = quote.first_child()?;
        let (data, outer) = (first.data(), quote.data().sourcepos);
        if !matches!(data.value, NodeValue::Paragraph)
            || data.sourcepos.start.line != outer.start.line
        {
            return None;
        }
        let line = self.lines_of(outer).start;
        let start = self.src.range(data.sourcepos)?.start;
        let end = self.src.lines.content(line, self.src.text).end;
        let name = self.src.text[start..end]
            .trim_end_matches([' ', '\t'])
            .strip_prefix("[!")?
            .strip_suffix(']')?;
        [
            ("note", Alert::Note),
            ("tip", Alert::Tip),
            ("important", Alert::Important),
            ("warning", Alert::Warning),
            ("caution", Alert::Caution),
        ]
        .into_iter()
        .find_map(|(n, alert)| n.eq_ignore_ascii_case(name).then_some(alert))
    }

    fn number(&mut self, label: &str) -> Option<u32> {
        let root = self.root;
        self.numbers
            .get_or_insert_with(|| {
                root.descendants()
                    .filter_map(|n| match &n.data().value {
                        NodeValue::FootnoteReference(r) => Some((r.name.clone(), r.ix)),
                        _ => None,
                    })
                    .collect()
            })
            .get(label)
            .copied()
    }

    // ---- One block ----

    /// Starts the block of the lines `lines`.
    fn begin(&mut self, lines: Range<usize>) {
        let range = self.src.lines.range(lines, self.src.text);
        self.body.clear();
        self.base = range.start;
        self.cursor = self.base;
        for i in 0..self.path.len() {
            let kind = match &self.path[i].kind {
                OpenKind::Quote(alert) => Within::Quote { alert: *alert },
                OpenKind::Item {
                    opens_list,
                    number,
                    tight,
                    task,
                } => Within::Item {
                    opens_list: *opens_list,
                    number: *number,
                    tight: *tight,
                    task: task.map(|(checked, _)| checked),
                },
                OpenKind::Footnote(label) => {
                    let label = label.clone();
                    Within::Footnote {
                        number: self.number(&label),
                        label: self.body.intern(&label),
                    }
                }
            };
            let opens = !self.path[i].used;
            self.body.path.push(Container { opens, kind });
        }
        // The brackets may be on a later line than the marker of the item.
        if let Some(Open {
            kind:
                OpenKind::Item {
                    task: Some((_, at)),
                    ..
                },
            ..
        }) = self.path.last()
            && range.contains(at)
        {
            let at = *at;
            self.mark(at - 1..at + 2, MarkKind::Task);
        }
    }

    /// Hands out the block that ends before line `end`.
    fn finish(&mut self, kind: Kind, end: usize) {
        let to = self.src.lines.start(end, self.src.text);
        if self.cursor < to {
            self.push(self.cursor, What::Hidden);
        }
        self.body.kind = kind;
        self.body.len = (to - self.base) as u32;
        for open in &mut self.path {
            open.used = true;
        }
        self.next = end;
        (self.sink)(self.base..to, &self.body);
    }

    fn push(&mut self, at: usize, what: What) {
        self.body.spans.push(Span {
            start: (at - self.base) as u32,
            what,
        });
    }

    /// Displays `what` for `range`. Everything between the last span and this
    /// one is syntax.
    fn put(&mut self, range: Range<usize>, what: What) -> Checked {
        if range.start < self.cursor {
            return Err(Fault);
        }
        if range.is_empty() {
            return Ok(());
        }
        if self.cursor < range.start {
            self.push(self.cursor, What::Hidden);
        }
        self.push(range.start, what);
        self.cursor = range.end;
        Ok(())
    }

    /// Displays source as it is, except for NUL.
    fn plain(&mut self, range: Range<usize>) -> Checked {
        let mut from = range.start;
        for (i, _) in self.src.text[range.clone()].match_indices('\0') {
            let at = range.start + i;
            self.put(from..at, What::Text)?;
            self.put(at..at + 1, What::Nul)?;
            from = at + 1;
        }
        self.put(from..range.end, What::Text)
    }

    fn mark(&mut self, range: Range<usize>, kind: MarkKind) {
        self.body.marks.push(Mark {
            start: (range.start - self.base) as u32,
            end: (range.end - self.base) as u32,
            kind,
        });
    }

    // ---- Kinds of blocks ----

    fn front_matter(&mut self) {
        if self.src.front > 0 {
            self.raw(Kind::FrontMatter, 0..self.src.front);
        }
    }

    /// The lines before `line` that no leaf covers: blank ones, and those that
    /// hold only the markers of containers.
    fn gap(&mut self, line: usize) {
        if line <= self.next {
            return;
        }
        let lines = self.next..line;
        let text = &self.src.text[self.src.lines.range(lines.clone(), self.src.text)];
        let opens = self.path.iter().any(|o| !o.used);
        let marker = |c: char| opens && (c.is_ascii_digit() || "+-*.)[]xX".contains(c));
        let label = self
            .path
            .iter()
            .any(|o| !o.used && matches!(o.kind, OpenKind::Footnote(_)));
        let syntax =
            |c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '>' | '\u{feff}') || marker(c);
        if !label && !text.chars().all(syntax) {
            self.faults += 1;
            self.source(lines);
            return;
        }
        self.begin(lines.clone());
        self.finish(
            Kind::Blank {
                lines: lines.len() as u32,
            },
            lines.end,
        );
    }

    /// Lines shown as they are written.
    fn raw(&mut self, kind: Kind, lines: Range<usize>) {
        self.begin(lines.clone());
        self.body.marks.clear();
        for line in lines.clone() {
            let content = self.src.lines.content(line, self.src.text);
            let next = self.src.lines.start(line + 1, self.src.text);
            // Lines follow each other, so neither can fail.
            let _ = self.plain(content.clone());
            let _ = self.put(content.end..next, What::Break(Break::Line));
        }
        self.finish(kind, lines.end);
    }

    fn source(&mut self, lines: Range<usize>) {
        self.raw(Kind::Source, lines);
    }

    fn leaf(&mut self, node: Node<'_>, mut lines: Range<usize>) {
        // comrak ends a block at its last line that is not blank, but blank
        // lines do belong to an open fence and to HTML.
        match &node.data().value {
            NodeValue::CodeBlock(code) if code.fenced => {
                let fences = 1 + usize::from(code.closed);
                lines.end = lines.start + fences + code.literal.split_inclusive('\n').count();
            }
            NodeValue::HtmlBlock(html) => {
                lines.end = lines.start + html.literal.split_inclusive('\n').count();
            }
            _ => {}
        }
        if lines.start < self.next || lines.is_empty() || lines.end > self.src.lines.count() {
            // Two leaves on one line: the first one has it.
            self.faults += 1;
            return;
        }
        let mut from = lines.start;
        if let [
            Open {
                kind: OpenKind::Quote(Some(_)),
                used: false,
            },
        ] = self.path[..]
        {
            self.begin(from..from + 1);
            from += 1;
            self.finish(Kind::AlertMarker, from);
            if from == lines.end {
                return;
            }
        }
        self.begin(from..lines.end);
        match self.content(node, from..lines.end) {
            Ok(kind) => self.finish(kind, lines.end),
            Err(Fault) => {
                self.faults += 1;
                self.source(from..lines.end);
            }
        }
    }

    fn content(&mut self, node: Node<'_>, lines: Range<usize>) -> Result<Kind, Fault> {
        let data = node.data();
        Ok(match &data.value {
            NodeValue::Paragraph => {
                // Like cmark-gfm, comrak drops the backslash of `\|` in a
                // paragraph that runs into a table, before it reads inlines.
                let table = node.next_sibling().is_some_and(|next| {
                    let next = next.data();
                    matches!(next.value, NodeValue::Table(_))
                        && next.sourcepos.start.line == data.sourcepos.end.line + 1
                });
                self.inlines(node, table)?;
                Kind::Paragraph
            }
            NodeValue::Heading(heading) => {
                self.inlines(node, false)?;
                Kind::Heading {
                    level: heading.level,
                }
            }
            NodeValue::CodeBlock(code) => self.code(code, data.sourcepos, lines)?,
            NodeValue::HtmlBlock(html) => {
                self.verbatim(lines, &html.literal)?;
                self.html()?;
                Kind::Html
            }
            NodeValue::ThematicBreak(_) => Kind::Rule,
            NodeValue::LinkReferenceDefinition(_) => {
                self.definition(lines, data.sourcepos)?;
                Kind::Definition
            }
            NodeValue::Table(table) => {
                self.table(node, &table.alignments)?;
                Kind::Table {
                    columns: table.num_columns as u32,
                }
            }
            _ => return Err(Fault),
        })
    }

    fn definition(&mut self, lines: Range<usize>, at: Sourcepos) -> Checked {
        let start = self.src.range(at).ok_or(Fault)?.start;
        let quotes = self
            .path
            .iter()
            .filter(|o| matches!(o.kind, OpenKind::Quote(_)))
            .count();
        for line in lines.clone() {
            let content = self.src.lines.content(line, self.src.text);
            let from = if line == lines.start {
                start
            } else {
                // At most one `>` for every quote, and the blanks beside them.
                let mut from = content.start;
                for _ in 0..quotes {
                    let rest = self.src.text[from..content.end].trim_start_matches([' ', '\t']);
                    match rest.strip_prefix('>') {
                        Some(rest) => from = content.end - rest.len(),
                        None => break,
                    }
                }
                from
            };
            self.plain(from..content.end)?;
            if line + 1 < lines.end {
                let next = self.src.lines.start(line + 1, self.src.text);
                self.put(content.end..next, What::Break(Break::Line))?;
            }
        }
        Ok(())
    }

    fn code(
        &mut self,
        code: &NodeCodeBlock,
        at: Sourcepos,
        lines: Range<usize>,
    ) -> Result<Kind, Fault> {
        let word = code.info.split([' ', '\t', '\n', '\r']).next();
        if code.fenced && word == Some("math") {
            let tex = self.body.intern(&code.literal);
            let range = self.src.range(at).ok_or(Fault)?;
            self.put(range, What::Math { display: true, tex })?;
            return Ok(Kind::Math);
        }
        let inner = if code.fenced {
            lines.start + 1..lines.end - usize::from(code.closed)
        } else {
            lines
        };
        self.verbatim(inner, &code.literal)?;
        for row in std::mem::take(&mut self.rows) {
            self.row(&row)?;
        }
        Ok(Kind::Code {
            fence: match word {
                _ if !code.fenced => Fence::Indented,
                Some("mermaid") => Fence::Mermaid,
                _ => Fence::Plain,
            },
            info: self.body.intern(&code.info),
        })
    }

    /// Displays one verbatim line and its ending.
    fn row(&mut self, row: &Row) -> Checked {
        self.tab(row)?;
        self.plain(row.range.clone())?;
        self.put(row.range.end..row.next, What::Break(Break::Line))
    }

    /// Displays what is left of a tab before a verbatim line.
    fn tab(&mut self, row: &Row) -> Checked {
        if row.tab == 0 {
            return Ok(());
        }
        let blanks = self.body.intern(&"   "[..row.tab as usize]);
        self.put(row.range.start - 1..row.range.start, What::Decoded(blanks))
    }

    /// Finds the lines of `literal` in the source lines `lines`, into `rows`.
    /// Every one is the end of its source line, except that a tab may have been
    /// used up in part.
    fn verbatim(&mut self, lines: Range<usize>, literal: &str) -> Checked {
        self.rows.clear();
        let mut literal = literal.split_inclusive('\n');
        for line in lines {
            let content = self.src.lines.content(line, self.src.text);
            let source = &self.src.text[content.clone()];
            let Some(want) = literal.next() else {
                // Blank lines at the end of indented code belong to no block.
                if source.contains(|c| !matches!(c, ' ' | '\t' | '>')) {
                    return Err(Fault);
                }
                continue;
            };
            let want = want.strip_suffix('\n').unwrap_or(want);
            let blanks = want.len() - want.trim_start_matches(' ').len();
            let tab = (0..=blanks.min(3))
                .find(|n| {
                    source
                        .strip_suffix(&want[*n..])
                        .is_some_and(|before| *n == 0 || before.ends_with('\t'))
                })
                .ok_or(Fault)?;
            self.rows.push(Row {
                range: content.end - (want.len() - tab)..content.end,
                tab: tab as u8,
                next: self.src.lines.start(line + 1, self.src.text),
            });
        }
        match literal.next() {
            None => Ok(()),
            Some(_) => Err(Fault),
        }
    }

    /// Displays `rows` as HTML: comments are hidden, the rest is literal.
    fn html(&mut self) -> Checked {
        let text = self.src.text;
        let rows = std::mem::take(&mut self.rows);
        // The position of the next character to display.
        let mut from = 0;
        for i in 0..rows.len() {
            let row = &rows[i].range;
            if from <= row.start {
                self.tab(&rows[i])?;
                from = row.start;
            }
            while from <= row.end
                && let Some(at) = text[from..row.end].find("<!--")
            {
                let open = from + at;
                let Some(close) = comment_end(text, open, &rows[i..]) else {
                    break;
                };
                self.plain(from..open)?;
                self.put(open..close, What::Comment)?;
                from = close;
            }
            if from <= row.end {
                self.plain(from..row.end)?;
                self.put(row.end..rows[i].next, What::Break(Break::Line))?;
            }
        }
        self.rows = rows;
        Ok(())
    }

    fn table(&mut self, node: Node<'_>, alignments: &[TableAlignment]) -> Checked {
        for row in node.children() {
            let data = row.data();
            let NodeValue::TableRow(kind) = &data.value else {
                return Err(Fault);
            };
            let range = self.src.range(data.sourcepos).ok_or(Fault)?;
            let header = kind.header;
            self.mark(range, MarkKind::Row { header });
            for (cell, align) in row.children().zip(alignments) {
                let range = self.src.range(cell.data().sourcepos).ok_or(Fault)?;
                let align = match align {
                    TableAlignment::None => Align::None,
                    TableAlignment::Left => Align::Left,
                    TableAlignment::Center => Align::Center,
                    TableAlignment::Right => Align::Right,
                };
                self.mark(range, MarkKind::Cell { align });
                self.inlines(cell, true)?;
            }
        }
        Ok(())
    }

    // ---- Inlines ----

    /// Displays the inline content of a paragraph, a heading or a cell, from
    /// the start of the block on.
    fn inlines(&mut self, node: Node<'_>, cell: bool) -> Checked {
        let from = self.base;
        let mut line = LineStart::default();
        // The end of the last extended autolink.
        let mut address = 0;
        for edge in node.traverse().skip(1) {
            let NodeEdge::Start(inline) = edge else {
                continue;
            };
            let data = inline.data();
            let range = self.src.range(data.sourcepos).ok_or(Fault)?;
            if range.start < from {
                // The marker line of an alert, which is a block of its own.
                continue;
            }
            line.enter(&data.value, &range);
            if let NodeValue::Text(literal) = &data.value {
                self.text(range.clone(), literal, cell, range.end > address)?;
                continue;
            }
            if matches!(data.value, NodeValue::Link(_))
                && dialect::is_extended(self.src.text, &range)
            {
                address = range.end;
            }
            self.inline(&data.value, range, cell, &line)?;
        }
        Ok(())
    }

    fn inline(
        &mut self,
        value: &NodeValue,
        range: Range<usize>,
        cell: bool,
        line: &LineStart,
    ) -> Checked {
        let text = self.src.text;
        match value {
            // The character is a text inside; the backslash is in no node.
            NodeValue::Escaped => Ok(()),
            NodeValue::SoftBreak | NodeValue::LineBreak => {
                let next = align::line_end(text, range.start, text.len()).1;
                let kind = match value {
                    NodeValue::SoftBreak => Break::Soft,
                    _ => Break::Hard,
                };
                self.put(range.start..next, What::Break(kind))
            }
            NodeValue::Code(code) => {
                let n = code.num_backticks;
                if range.len() < 2 * n {
                    return Err(Fault);
                }
                self.mark(range.clone(), MarkKind::Code);
                self.span_of_code(range.start + n..range.end - n, &code.literal, cell)
            }
            NodeValue::HtmlInline(html) => {
                if html.starts_with("<!--") {
                    self.put(range, What::Comment)
                } else if is_line_break(html) {
                    self.put(range, What::Break(Break::Tag))
                } else {
                    self.mark(range.clone(), MarkKind::Html);
                    self.literal(range, html, cell)
                }
            }
            NodeValue::Emph(_) => {
                self.mark(range, MarkKind::Emph);
                Ok(())
            }
            NodeValue::Strong(_) => {
                self.mark(range, MarkKind::Strong);
                Ok(())
            }
            NodeValue::Strikethrough(_) => {
                self.mark(range, MarkKind::Strike);
                Ok(())
            }
            NodeValue::Link(link) => {
                if !dialect::wrong_link(text, &range, line) {
                    let (url, title) = self.target(&range, link)?;
                    self.mark(range, MarkKind::Link { url, title });
                }
                Ok(())
            }
            NodeValue::Image(link) => {
                let (url, title) = self.target(&range, link)?;
                self.mark(range, MarkKind::Image { url, title });
                Ok(())
            }
            NodeValue::FootnoteReference(note) => {
                let label = self.body.intern(&note.name);
                let number = note.ix;
                self.put(range, What::Footnote { label, number })
            }
            NodeValue::Math(math) => {
                if dialect::wrong_math(text, &range) {
                    let inner = range.start + 1..range.end - 1;
                    self.plain(range.start..inner.start)?;
                    self.literal(inner.clone(), &math.literal, cell)?;
                    return self.plain(inner.end..range.end);
                }
                let tex = self.body.intern(&math.literal);
                let display = math.display_math;
                self.put(range, What::Math { display, tex })
            }
            _ => Err(Fault),
        }
    }

    /// Text that comrak took without decoding anything in it.
    fn literal(&mut self, range: Range<usize>, literal: &str, cell: bool) -> Checked {
        let how = Spelling {
            newline: b'\n',
            cell,
        };
        let mut pieces = std::mem::take(&mut self.pieces);
        pieces.clear();
        if !align::align(self.src.seen, range, literal, how, &mut pieces) {
            return Err(Fault);
        }
        for piece in &pieces {
            match piece {
                Piece::Same(r) => self.plain(r.clone())?,
                Piece::Newline(r) => self.put(r.clone(), What::Break(Break::Soft))?,
            }
        }
        self.pieces = pieces;
        Ok(())
    }

    /// The inside of a code span: line endings are spaces, and one space at
    /// each end may have been dropped.
    fn span_of_code(&mut self, inner: Range<usize>, literal: &str, cell: bool) -> Checked {
        let how = Spelling {
            newline: b' ',
            cell,
        };
        let mut pieces = std::mem::take(&mut self.pieces);
        pieces.clear();
        let seen = self.src.seen;
        let mut shown = 0..literal.len();
        if !align::align(seen, inner.clone(), literal, how, &mut pieces) {
            pieces.clear();
            let padded = format!(" {literal} ");
            if !align::align(seen, inner, &padded, how, &mut pieces) {
                return Err(Fault);
            }
            shown = 1..literal.len() + 1;
        }
        let mut at = 0;
        for piece in &pieces {
            match piece {
                Piece::Same(r) => {
                    let from = shown.start.saturating_sub(at).min(r.len());
                    let to = (shown.end - at).min(r.len());
                    self.plain(r.start + from..r.start + to)?;
                    at += r.len();
                }
                Piece::Newline(r) => {
                    if shown.contains(&at) {
                        let space = self.body.intern(" ");
                        self.put(r.clone(), What::Decoded(space))?;
                    }
                    at += 1;
                }
            }
        }
        self.pieces = pieces;
        Ok(())
    }

    /// Text in which entities, unless `entities` is false, and `\|` in a cell
    /// stand for something else.
    fn text(
        &mut self,
        range: Range<usize>,
        literal: &str,
        cell: bool,
        entities: bool,
    ) -> Checked {
        let seen = &self.src.seen[range.clone()];
        if seen == literal {
            return self.plain(range);
        }
        let mut rest = literal;
        let (mut from, mut at) = (0, 0);
        while let Some(i) = seen[at..].find(['&', '\\']) {
            at += i;
            let decoded = if seen[at..].starts_with('&') {
                self.entities.decode(&seen[at..]).filter(|_| entities)
            } else {
                (cell && seen[at..].starts_with("\\|")).then_some((1, ""))
            };
            let Some((len, value)) = decoded else {
                at += 1;
                continue;
            };
            rest = rest.strip_prefix(&seen[from..at]).ok_or(Fault)?;
            rest = rest.strip_prefix(value).ok_or(Fault)?;
            let here = range.start + at..range.start + at + len;
            let shown = if value.is_empty() {
                What::Hidden
            } else {
                What::Decoded(self.body.intern(value))
            };
            self.plain(range.start + from..here.start)?;
            self.put(here, shown)?;
            at += len;
            from = at;
        }
        if rest != &seen[from..] {
            return Err(Fault);
        }
        self.plain(range.start + from..range.end)
    }

    /// The target and the title of a link or an image.
    fn target(&mut self, range: &Range<usize>, link: &NodeLink) -> Result<(Str, Str), Fault> {
        let masked = self.src.seen[range.clone()] != self.src.text[range.clone()];
        if masked && link.reference.is_none() {
            return self.masked_target(range, link);
        }
        Ok((self.body.intern(&link.url), self.body.intern(&link.title)))
    }

    /// The same for a link in which a byte was masked: the byte may lie in its
    /// target. comrak reads the target once more, from the real text.
    fn masked_target(
        &mut self,
        range: &Range<usize>,
        link: &NodeLink,
    ) -> Result<(Str, Str), Fault> {
        let real = &self.src.text[range.clone()];
        let seen = &self.src.seen[range.clone()];
        if !real.starts_with(['[', '!']) {
            // The address is the text itself, perhaps with a scheme before it.
            let address = |s: &'_ str| s.trim_start_matches('<').trim_end_matches('>').to_owned();
            let scheme = link.url.strip_suffix(&address(seen)).ok_or(Fault)?;
            let url = format!("{scheme}{}", address(real));
            return Ok((self.body.intern(&url), self.body.intern("")));
        }
        // A target has no bracket that is not escaped or paired, so its start is
        // the last `](` whose tail comrak reads as the same target.
        for (at, _) in real.rmatch_indices("](") {
            let tail = |s: &str| super::entity::reparse_link(&unprefixed(&s[at..]));
            if tail(seen).is_some_and(|(url, title)| url == link.url && title == link.title)
                && let Some((url, title)) = tail(real)
            {
                return Ok((self.body.intern(&url), self.body.intern(&title)));
            }
        }
        Err(Fault)
    }
}

/// `s` without the prefixes of its continuation lines.
fn unprefixed(s: &str) -> String {
    s.split_inclusive(['\n', '\r'])
        .enumerate()
        .map(|(i, line)| match i {
            0 => line,
            _ => line.trim_start_matches([' ', '\t', '>']),
        })
        .collect()
}

/// `<br>`, `<br/>` or `<br />` in any case, without attributes.
fn is_line_break(html: &str) -> bool {
    ["<br>", "<br/>", "<br />"]
        .iter()
        .any(|tag| html.eq_ignore_ascii_case(tag))
}

/// The end of the comment that opens at `open` in the first of `rows`, by
/// CommonMark 0.31.2; `None` if it does not close.
fn comment_end(text: &str, open: usize, rows: &[Row]) -> Option<usize> {
    let start = open + "<!--".len();
    let first = &text[start..rows[0].range.end];
    for short in [">", "->"] {
        if first.starts_with(short) {
            return Some(start + short.len());
        }
    }
    rows.iter().find_map(|row| {
        let from = row.range.start.max(start);
        let at = text.get(from..row.range.end)?.find("-->")?;
        Some(from + at + "-->".len())
    })
}
