//! From comrak's tree to blocks.
//!
//! **Postcondition:** the blocks handed out are in order and cover the text,
//! every line in exactly one of them. A block whose mapping cannot be proved
//! is handed out as [`Kind::Source`] and counted.

use std::{collections::HashSet, ops::Range};

use comrak::{
    Node,
    arena_tree::NodeEdge,
    nodes::{ListDelimType, ListType, NodeValue, Sourcepos},
};

use super::{
    block::{Buffers, Fault, Writer},
    content::before_table,
    dialect::{Overrules, Source},
    entity,
    model::{Alert, Body, Container, Kind, MarkKind, Within},
};

/// Receives a block: its range in the text, and what is in it.
pub(crate) type Sink<'a> = dyn FnMut(Range<usize>, &Body) + 'a;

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

struct Extract<'a> {
    src: Source<'a>,
    overrules: &'a Overrules,
    to: Writer<'a>,
    path: Vec<Open>,
    lists: Vec<List>,
    /// The first line that is in no block yet.
    next: usize,
    /// The folded labels of the footnotes so far.
    footnotes: HashSet<String>,
    faults: u32,
    sink: &'a mut Sink<'a>,
}

/// Hands out the blocks of `root`. Returns how many of them failed their check.
/// O(bytes + nodes), times the depth of the containers.
pub(crate) fn blocks<'a>(
    root: Node<'_>,
    src: Source<'a>,
    overrules: &'a Overrules,
    buffers: &'a mut Buffers,
    sink: &'a mut Sink<'a>,
) -> u32 {
    let mut extract = Extract {
        src,
        overrules,
        to: Writer::new(src, buffers),
        path: Vec::new(),
        lists: Vec::new(),
        next: 0,
        footnotes: HashSet::new(),
        faults: 0,
        sink,
    };
    if src.front > 0 {
        extract.raw(Kind::FrontMatter, 0..src.front);
    }
    extract.tree(root);
    extract.gap(src.lines.count());
    extract.faults
}

impl Extract<'_> {
    // ---- Containers ----

    fn tree(&mut self, root: Node<'_>) {
        let mut done: Option<Node<'_>> = None;
        for edge in root.traverse() {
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
                let row = task.symbol_sourcepos.start.line;
                if let Some(at) = symbol
                    && node
                        .first_child()
                        .is_none_or(|c| c.data().sourcepos.start.line > row)
                {
                    let line = row - 1 + self.src.front;
                    self.box_alone(lines.start, line, at, task.symbol.is_some());
                    return true;
                }
                self.item(symbol.map(|at| (task.symbol.is_some(), at)))
            }
            NodeValue::FootnoteDefinition(note) => {
                if !self.footnotes.insert(entity::label(&note.name).1) {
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

    // comrak detaches a paragraph containing only a task marker. It still
    // has content, even if a nested list follows. With a real separator
    // the box is an object. At EOF the brackets are plain text (§4).
    fn box_alone(&mut self, first: usize, line: usize, at: usize, checked: bool) {
        self.gap(first);
        let separated = matches!(
            self.src.text.as_bytes().get(at + 2),
            Some(b' ' | b'\t' | b'\r' | b'\n')
        );
        let kind = self.item(separated.then_some((checked, at)));
        self.path.push(Open { kind, used: false });
        self.gap(line); // The bullet may be on a line of its own.
        self.begin(line..line + 1);
        if !separated && self.to.plain(at - 1..at + 2).is_err() {
            self.faults += 1;
            self.source(line..line + 1);
        } else {
            self.finish(Kind::Paragraph, line + 1);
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

    // ---- One block ----

    /// Starts the block of the lines `lines`.
    fn begin(&mut self, lines: Range<usize>) {
        let range = self.src.lines.range(lines, self.src.text);
        self.to.begin(range.start);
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
                    let note = self.overrules.note(label);
                    let (label, number) = note.unwrap_or((label, None));
                    Within::Footnote {
                        label: self.to.body.intern(label),
                        number,
                    }
                }
            };
            let opens = !self.path[i].used;
            self.to.body.path.push(Container { opens, kind });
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
            self.to.mark(at - 1..at + 2, MarkKind::Task);
        }
    }

    /// Hands out the block that ends before line `end`.
    fn finish(&mut self, kind: Kind, end: usize) {
        let end_of_block = self.src.lines.start(end, self.src.text);
        let range = self.to.finish(kind, end_of_block);
        for open in &mut self.path {
            open.used = true;
        }
        self.next = end;
        (self.sink)(range, self.to.body);
    }

    // ---- Kinds of blocks ----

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
        self.to.body.marks.clear();
        // Nothing is displayed yet, and lines follow each other.
        let _ = self.to.source(lines.clone());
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
                self.to.inlines(node, before_table(node), self.overrules)?;
                Kind::Paragraph
            }
            NodeValue::Heading(heading) => {
                self.to.inlines(node, false, self.overrules)?;
                Kind::Heading {
                    level: heading.level,
                }
            }
            NodeValue::CodeBlock(code) => self.to.code(code, data.sourcepos, lines)?,
            NodeValue::HtmlBlock(html) => {
                self.to.html(lines, &html.literal)?;
                Kind::Html
            }
            NodeValue::ThematicBreak(_) => Kind::Rule,
            NodeValue::LinkReferenceDefinition(_) => {
                let quote = |o: &&Open| matches!(o.kind, OpenKind::Quote(_));
                let quotes = self.path.iter().filter(quote).count();
                self.to.definition(lines, data.sourcepos, quotes)?;
                Kind::Definition
            }
            NodeValue::Table(table) => {
                self.to.table(node, &table.alignments, self.overrules)?;
                Kind::Table {
                    columns: table.num_columns as u32,
                }
            }
            _ => return Err(Fault),
        })
    }
}
