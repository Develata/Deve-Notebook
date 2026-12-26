//! The block that is being built.

use std::ops::Range;

use super::{
    align::Piece,
    dialect::Source,
    entity::Tables,
    model::{Body, Kind, Mark, MarkKind, Span, What},
    verbatim::Row,
};

/// The mapping of a block does not agree with comrak.
pub(crate) struct Fault;
pub(crate) type Checked = Result<(), Fault>;

/// Memory that lives from one parse to the next.
#[derive(Default)]
pub(crate) struct Buffers {
    body: Body,
    pieces: Vec<Piece>,
    rows: Vec<Row>,
    tables: Tables,
}

impl Buffers {
    pub fn tables(&mut self) -> &mut Tables {
        &mut self.tables
    }
}

/// Fills a [`Body`] from left to right.
///
/// **Invariant:** the spans of the body cover `base..cursor`. What is passed
/// over becomes hidden syntax, and going back is a [`Fault`], so nothing can be
/// lost or displayed twice.
pub(crate) struct Writer<'a> {
    pub src: Source<'a>,
    pub body: &'a mut Body,
    /// The start of the block in the text.
    pub base: usize,
    /// The end of the last span.
    cursor: usize,
    pub pieces: &'a mut Vec<Piece>,
    pub rows: &'a mut Vec<Row>,
    pub tables: &'a mut Tables,
}

impl<'a> Writer<'a> {
    pub fn new(src: Source<'a>, buffers: &'a mut Buffers) -> Self {
        let Buffers {
            body,
            pieces,
            rows,
            tables,
        } = buffers;
        Self {
            src,
            body,
            base: 0,
            cursor: 0,
            pieces,
            rows,
            tables,
        }
    }

    /// Starts a block at `base`.
    pub fn begin(&mut self, base: usize) {
        self.body.clear();
        self.base = base;
        self.cursor = base;
    }

    /// Ends the block at `end`, and returns its range.
    pub fn finish(&mut self, kind: Kind, end: usize) -> Range<usize> {
        if self.cursor < end {
            self.push(self.cursor, What::Hidden);
        }
        self.body.kind = kind;
        self.body.len = (end - self.base) as u32;
        self.base..end
    }

    fn push(&mut self, at: usize, what: What) {
        self.body.spans.push(Span {
            start: (at - self.base) as u32,
            what,
        });
    }

    /// Displays `what` for `range`. Everything between the last span and this
    /// one is syntax.
    pub fn put(&mut self, range: Range<usize>, what: What) -> Checked {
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
    pub fn plain(&mut self, range: Range<usize>) -> Checked {
        let mut from = range.start;
        for (i, _) in self.src.text[range.clone()].match_indices('\0') {
            let at = range.start + i;
            self.put(from..at, What::Text)?;
            self.put(at..at + 1, What::Nul)?;
            from = at + 1;
        }
        self.put(from..range.end, What::Text)
    }

    pub fn mark(&mut self, range: Range<usize>, kind: MarkKind) {
        self.body.marks.push(Mark {
            start: (range.start - self.base) as u32,
            end: (range.end - self.base) as u32,
            kind,
        });
    }
}
