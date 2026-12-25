//! The inline content of a paragraph, a heading or a cell: its lines without
//! the prefixes of the containers, and where each byte of it lies in the text.

use std::ops::Range;

use comrak::{Node, nodes::NodeValue};

use super::{block::Fault, dialect::Source};

/// Columns from one tab stop to the next.
const TAB: usize = 4;

/// Inline content. Every line ending is one newline.
#[derive(Debug, Default)]
pub(crate) struct Content {
    pub text: String,
    /// Stretches that lie in the text as they are: where each one starts in
    /// `self.text`, and where in the source. Never empty, except for a
    /// content without bytes.
    runs: Vec<(u32, u32)>,
}

impl Content {
    /// Adds source, without the backslash before a `|` if `pipes`.
    fn add(&mut self, text: &str, range: Range<usize>, pipes: bool) {
        let mut from = range.start;
        if pipes {
            let bytes = &text.as_bytes()[..range.end];
            let mut at = range.start;
            while let Some(i) = bytes[at..].iter().position(|b| *b == b'\\') {
                at += i;
                if bytes.get(at + 1) == Some(&b'|') {
                    self.same(text, from..at);
                    from = at + 1;
                }
                at = (at + 2).min(range.end);
            }
        }
        self.same(text, from..range.end);
    }

    fn same(&mut self, text: &str, range: Range<usize>) {
        if !range.is_empty() {
            self.runs.push((self.text.len() as u32, range.start as u32));
            self.text.push_str(&text[range]);
        }
    }

    /// Adds a newline for the line ending at `at`.
    fn newline(&mut self, at: usize) {
        self.runs.push((self.text.len() as u32, at as u32));
        self.text.push('\n');
    }

    /// The run that holds byte `at`.
    fn run(&self, at: usize) -> (usize, usize) {
        let i = self.runs.partition_point(|r| r.0 as usize <= at);
        let (own, source) = self.runs[i.saturating_sub(1)];
        (own as usize, source as usize)
    }

    /// Where byte `at` lies in the text.
    pub fn start(&self, at: usize) -> usize {
        let (own, source) = self.run(at);
        source + (at - own)
    }

    /// Where what ends before `at` ends in the text, which is `text`.
    pub fn end(&self, at: usize, text: &str) -> usize {
        let last = self.start(at - 1);
        let crlf = text.as_bytes()[last..].starts_with(b"\r\n");
        last + 1 + usize::from(crlf && self.text.as_bytes()[at - 1] == b'\n')
    }

    pub fn range(&self, range: &Range<usize>, text: &str) -> Range<usize> {
        self.start(range.start)..self.end(range.end, text)
    }

    /// The stretches of source that make up `range`, in order, line endings
    /// apart from the rest. `true` for a line ending.
    pub fn pieces<'a>(
        &'a self,
        range: Range<usize>,
        text: &'a str,
    ) -> impl Iterator<Item = (Range<usize>, bool)> + 'a {
        let mut at = range.start;
        std::iter::from_fn(move || {
            if at >= range.end {
                return None;
            }
            let i = self.runs.partition_point(|r| r.0 as usize <= at);
            let end = self.runs.get(i).map_or(range.end, |r| r.0 as usize);
            let end = end.min(range.end);
            let newline = self.text.as_bytes()[at] == b'\n';
            let piece = self.range(&(at..end), text);
            at = end;
            Some((piece, newline))
        })
    }

    /// Drops the blanks at the end.
    fn trimmed(mut self) -> Self {
        let blank = [' ', '\t', '\n', '\r'];
        self.text.truncate(self.text.trim_end_matches(blank).len());
        while self.runs.len() > 1
            && self
                .runs
                .last()
                .is_some_and(|r| r.0 as usize >= self.text.len())
        {
            self.runs.pop();
        }
        self
    }
}

/// The content of `node`, a paragraph or a heading. `pipes` if a backslash
/// before `|` is dropped in it, as in a cell.
pub(crate) fn of_block(node: Node<'_>, src: Source<'_>, pipes: bool) -> Result<Content, Fault> {
    let data = node.data();
    let at = data.sourcepos;
    let start = src.range(at).ok_or(Fault)?.start;
    let first = at.start.line - 1 + src.front;
    let mut lines = first..at.end.line + src.front;
    let mut content = Content::default();
    if let NodeValue::Heading(heading) = &data.value {
        if !heading.setext {
            let line = src.lines.content(first, src.text);
            content.add(src.text, title(src.text, start..line.end), pipes);
            return Ok(content.trimmed());
        }
        lines.end -= 1;
    }
    let path = Path::of(node, src)?;
    let last = lines.end.saturating_sub(1);
    for line in lines {
        let range = src.lines.content(line, src.text);
        let from = if line == first {
            start
        } else {
            let cursor = path.descend(line, src);
            cursor.at + cursor.indent().1
        };
        content.add(src.text, from.min(range.end)..range.end, pipes);
        if line < last {
            content.newline(range.end);
        }
    }
    Ok(content.trimmed())
}

/// The content of a cell.
pub(crate) fn of_cell(cell: Node<'_>, src: Source<'_>) -> Result<Content, Fault> {
    let mut range = src.range(cell.data().sourcepos).ok_or(Fault)?;
    let inner = src.text[range.clone()].trim_start_matches([' ', '\t']);
    range.start = range.end - inner.len();
    let mut content = Content::default();
    content.add(src.text, range, true);
    Ok(content.trimmed())
}

/// What an ATX heading says: without the `#` before it, and without those that
/// close it.
fn title(text: &str, line: Range<usize>) -> Range<usize> {
    let blank = [' ', '\t'];
    let s = text[line.clone()].trim_start_matches('#');
    let s = s.trim_start_matches(blank);
    let start = line.end - s.len();
    let s = s.trim_end_matches(blank);
    let open = s.trim_end_matches('#');
    let s = if open.len() < s.len() && (open.is_empty() || open.ends_with(blank)) {
        open.trim_end_matches(blank)
    } else {
        s
    };
    start..start + s.len()
}

/// Whether a paragraph runs into a table. Like cmark-gfm, comrak then drops the
/// backslash of `\|` in it, before it reads inlines.
pub(crate) fn before_table(node: Node<'_>) -> bool {
    let paragraph = matches!(node.data().value, NodeValue::Paragraph);
    let next = node.next_sibling().filter(|_| paragraph);
    next.is_some_and(|next| {
        let next = next.data();
        matches!(next.value, NodeValue::Table(_))
            && next.sourcepos.start.line == node.data().sourcepos.end.line + 1
    })
}

/// The containers around a block, outermost first, as far as they say where
/// the content of a line begins.
struct Path(Vec<Frame>);

struct Frame {
    kind: Prefix,
    /// The line on which the container starts.
    first: usize,
}

enum Prefix {
    Quote,
    /// Columns between the start of the marker's line and the content.
    Item(usize),
    /// Where the marker of the definition starts in the text.
    Footnote(usize),
}

impl Path {
    fn of(node: Node<'_>, src: Source<'_>) -> Result<Self, Fault> {
        let mut path = Self(Vec::new());
        let around: Vec<_> = node.ancestors().skip(1).collect();
        for container in around.into_iter().rev() {
            let data = container.data();
            let first = (data.sourcepos.start.line + src.front).saturating_sub(1);
            let kind = match &data.value {
                NodeValue::BlockQuote => Prefix::Quote,
                NodeValue::Item(item) => Prefix::Item(item.marker_offset + item.padding),
                // comrak forgets the width of an item once it has a checkbox.
                NodeValue::TaskItem(_) => {
                    let marker = src.range(data.sourcepos).ok_or(Fault)?.start;
                    Prefix::Item(path.descend(first, src).width(marker))
                }
                NodeValue::FootnoteDefinition(_) => {
                    Prefix::Footnote(src.range(data.sourcepos).ok_or(Fault)?.start)
                }
                _ => continue,
            };
            path.0.push(Frame { kind, first });
        }
        Ok(path)
    }

    /// Goes past the prefixes at the start of `line`, up to the first one that
    /// is not there: then the line continues a paragraph lazily.
    fn descend<'a>(&self, line: usize, src: Source<'a>) -> Cursor<'a> {
        let range = src.lines.content(line, src.text);
        // A byte order mark has no width.
        let has_mark = line == 0 && src.text.starts_with('\u{feff}');
        let mut cursor = Cursor {
            line: &src.text.as_bytes()[..range.end],
            at: range.start + if has_mark { 3 } else { 0 },
            column: 0,
        };
        for frame in &self.0 {
            let opens = frame.first == line;
            let (columns, blanks) = cursor.indent();
            match frame.kind {
                Prefix::Quote => {
                    if columns > 3 || cursor.line.get(cursor.at + blanks) != Some(&b'>') {
                        break;
                    }
                    cursor.advance(columns + 1);
                    if cursor.indent().0 > 0 {
                        cursor.advance(1);
                    }
                }
                Prefix::Item(width) if opens || columns >= width => cursor.advance(width),
                Prefix::Footnote(marker) if opens => {
                    let label = cursor.line[marker..].windows(2).position(|w| w == b"]:");
                    let end = marker + label.map_or(0, |i| i + 2);
                    cursor.advance(columns + end - marker);
                    cursor.advance(cursor.indent().0);
                }
                Prefix::Footnote(_) if columns >= 4 => cursor.advance(4),
                _ => break,
            }
        }
        cursor
    }
}

/// A place in a line, in bytes and in columns. A tab may be used up in part:
/// then `at` is still before it, and `column` is not.
struct Cursor<'a> {
    line: &'a [u8],
    at: usize,
    column: usize,
}

impl Cursor<'_> {
    /// The blanks from here on: how many columns, and how many bytes.
    fn indent(&self) -> (usize, usize) {
        let mut column = self.column;
        let mut bytes = 0;
        for b in &self.line[self.at.min(self.line.len())..] {
            column += match b {
                b' ' => 1,
                b'\t' => TAB - column % TAB,
                _ => break,
            };
            bytes += 1;
        }
        (column - self.column, bytes)
    }

    fn advance(&mut self, mut columns: usize) {
        while columns > 0 && self.at < self.line.len() {
            let wide = match self.line[self.at] {
                b'\t' => TAB - self.column % TAB,
                _ => 1,
            };
            let taken = wide.min(columns);
            self.column += taken;
            columns -= taken;
            if taken == wide {
                self.at += 1;
            }
        }
    }

    /// The columns from here to the content of the item whose marker starts at
    /// `marker`.
    fn width(mut self, marker: usize) -> usize {
        let from = self.column;
        self.advance(self.indent().0);
        let digits = self.line[marker..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count();
        self.advance(digits + 1);
        let blanks = match self.indent() {
            (columns @ 1..=4, bytes) if self.at + bytes < self.line.len() => columns,
            _ => 1,
        };
        self.column + blanks - from
    }
}
