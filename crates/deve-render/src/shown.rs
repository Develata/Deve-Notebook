//! What a block displays, and where each part of it stands in the source.
//!
//! The displayed text is cut into *units*, each of which ends hard. Between two
//! units may stand a `\n`, which is in the text and in no unit.

use std::{ops::Range, sync::Arc};
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    changes::{Affinity, Pos},
    externals::{Look as State, Of, Seen},
    math::{self, Formula},
    reveal::Reveal,
    settings::Mode,
    source::model::{Alert, Align, Body, Break, Fence, Kind, Mark, MarkKind, Str, What, Within},
    text::{OBJECT, Style},
};

/// How a piece of the source is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Way {
    /// As it is, byte for byte.
    Same,
    /// As something else, and there is no place inside of it.
    Whole,
    /// Not at all.
    Nothing,
}

/// It ends where the next one starts, in the source and in the displayed text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Piece {
    pub source: u32,
    pub shown: u32,
    pub way: Way,
}

/// Of an address, or of the source of an image, so many characters are shown.
const LONGEST: usize = 256;

/// The text in place of an image stands between these, which have no width. So its
/// letters stay together, whatever direction they and those around them have, and
/// the caret beside it is not among them.
const ISOLATE: char = '\u{2068}';
const END: char = '\u{2069}';

/// The type that a block is set in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Base {
    #[default]
    Text,
    Code,
    /// From 1 to 6.
    Heading(u8),
}

/// A stretch of the displayed text in one style. It ends where the next one
/// starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Look {
    pub start: u32,
    pub style: Style,
}

/// Something in place of text.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Object {
    pub source: Range<u32>,
    pub shown: Range<u32>,
    pub thing: Thing,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Thing {
    Formula(Arc<Formula>),
    TaskBox {
        checked: bool,
    },
    /// The number of a footnote. It is text.
    Footnote,
    /// An image. It is text if it cannot be drawn, and so is a diagram. All others
    /// are [`OBJECT`]s.
    Image(Seen),
    Diagram(Seen),
}

impl Thing {
    pub fn external(&self) -> Option<&Seen> {
        match self {
            Self::Image(seen) | Self::Diagram(seen) => Some(seen),
            _ => None,
        }
    }

    /// Whether it is a diagram that stands there as its source: text with places in
    /// it, and not one piece as every other object is.
    pub fn is_source(&self) -> bool {
        matches!(self, Self::Diagram(seen) if matches!(seen.look, State::Failed | State::Blocked))
    }
}

/// A link of the text. Those inside of a formula are in the formula.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Link {
    pub source: Range<u32>,
    pub shown: Range<u32>,
    /// In [`Body::text`].
    pub url: Str,
}

/// Displayed text that ends hard: a line, or a paragraph that flows.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Unit {
    pub shown: Range<u32>,
    /// The object that it consists of: a display formula or a diagram.
    pub alone: Option<u32>,
    /// The place in the source of an empty one.
    pub home: u32,
    /// So many bytes at its start are the syntax before a line that is shown as
    /// source. They stand in the indentation.
    pub hang: u32,
}

/// A cell of a table.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Cell {
    pub align: Align,
    /// None if the source does not have it.
    pub units: Range<usize>,
}

/// The cells of a table, row by row.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Cells {
    /// How many are in each row. 0 for a block that is no table, and for a table
    /// that is shown as source.
    pub columns: usize,
    /// Those with units come first in their row.
    pub cells: Vec<Cell>,
}

/// Offsets are relative to the block, in the source and in `text`.
///
/// **Invariants:**
/// 1. The pieces cover the source and the text. Both of their offsets ascend.
/// 2. The units ascend and do not overlap. Between two of them lies one `\n` or
///    nothing, and nothing lies before the first and after the last one.
/// 3. An empty unit has a `\n`, or the end of the text, on either side.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Shown {
    pub base: Base,
    pub text: String,
    /// Bytes of the source.
    pub len: u32,
    pub pieces: Vec<Piece>,
    pub looks: Vec<Look>,
    pub objects: Vec<Object>,
    /// In the order of the text. None is inside of another one.
    pub links: Vec<Link>,
    /// None for a block that shows nothing.
    pub units: Vec<Unit>,
    pub table: Cells,
}

/// What the text of a block depends on beside its source.
pub(crate) struct Around<'a> {
    pub mode: Mode,
    pub alerts: &'a [Arc<str>; 5],
    /// In [`Mode::Live`].
    pub reveal: &'a Reveal,
    /// Shows only this part, which is a formula in the text.
    pub only: Option<Range<u32>>,
    /// Lays out a formula that starts here in the block, in display style or in
    /// that of a line.
    pub formula: &'a mut dyn FnMut(u32, &str, bool) -> Arc<Formula>,
    /// Asks for an image or a diagram.
    pub external: &'a mut dyn FnMut(Of<'_>) -> Seen,
}

/// Whether a block shows nothing at all. O(spans).
pub(crate) fn is_silent(body: &Body, mode: Mode, reveal: &Reveal) -> bool {
    match (mode, body.kind) {
        (Mode::Source, _) => false,
        _ if *reveal != Reveal::Nothing => false,
        (Mode::Preview, Kind::Blank { .. } | Kind::Definition | Kind::FrontMatter) => true,
        // Nothing but comments.
        (_, Kind::Html) => body
            .spans
            .iter()
            .all(|s| matches!(s.what, What::Hidden | What::Comment | What::Break(_))),
        _ => false,
    }
}

impl Shown {
    /// What `body` displays. `source` is the text of the block. O(its size),
    /// beside its formulas.
    pub fn new(source: &str, body: &Body, around: &mut Around<'_>) -> Self {
        let mut builder = Builder {
            source,
            body,
            mode: around.mode,
            reveal: around.reveal,
            only: around.only.clone(),
            prefix: 0,
            out: Self {
                len: body.len,
                ..Self::default()
            },
            style: Style::default(),
            line: Line::Ended,
            waiting: None,
        };
        if !is_silent(body, around.mode, around.reveal) {
            builder.block(around);
            builder.finish();
        }
        builder.out
    }

    /// The displayed bytes of a piece.
    fn piece_end(&self, at: usize) -> (u32, u32) {
        let next = self.pieces.get(at + 1);
        next.map_or((self.len, self.text.len() as u32), |n| (n.source, n.shown))
    }

    /// Where a place of the source lies in the displayed text. Hidden syntax
    /// lies at the place where it is hidden. Inside of a piece that is shown as
    /// something else, it is the end that the affinity names. O(log pieces).
    pub fn place(&self, at: u32, affinity: Affinity) -> u32 {
        let next = self.pieces.partition_point(|p| p.source <= at);
        let Some(i) = next.checked_sub(1) else {
            return 0;
        };
        let piece = self.pieces[i];
        match piece.way {
            _ if at == piece.source => piece.shown,
            Way::Same => piece.shown + (at - piece.source),
            Way::Whole if affinity == Affinity::After || at >= self.piece_end(i).0 => {
                self.piece_end(i).1
            }
            Way::Whole | Way::Nothing => piece.shown,
        }
    }

    /// The displayed text of all pieces that `source` touches.
    pub fn cover(&self, source: Range<u32>) -> Range<u32> {
        let start = self.place(source.start, Affinity::Before);
        let end = self.place(source.end, Affinity::After);
        match source.is_empty() {
            true => start..start,
            false => start..end,
        }
    }

    /// The piece that shows the byte at `shown`.
    fn piece_at(&self, shown: u32) -> usize {
        self.pieces.partition_point(|p| p.shown <= shown) - 1
    }

    /// The piece in place of something else that `shown` lies inside of.
    pub fn whole_around(&self, shown: u32) -> Option<Range<u32>> {
        if shown as usize >= self.text.len() {
            return None;
        }
        let i = self.piece_at(shown);
        let piece = self.pieces[i];
        let is_inside = piece.way == Way::Whole && piece.shown < shown;
        is_inside.then(|| piece.shown..self.piece_end(i).1)
    }

    /// The name in the source of the stop at `shown` in `unit`: on the side
    /// that `affinity` says, or on the only one that there is.
    pub fn name(&self, unit: usize, shown: u32, affinity: Affinity) -> Pos {
        let Unit {
            shown: range, home, ..
        } = &self.units[unit];
        if range.is_empty() {
            return Pos {
                offset: *home as usize,
                affinity: Affinity::After,
            };
        }
        let before = match affinity {
            Affinity::Before => shown > range.start,
            Affinity::After => shown == range.end,
        };
        let i = self.piece_at(if before { shown - 1 } else { shown });
        let piece = self.pieces[i];
        let offset = match piece.way {
            Way::Same => piece.source + (shown - piece.shown),
            _ if before => self.piece_end(i).0,
            _ => piece.source,
        };
        Pos {
            offset: offset as usize,
            affinity: match before {
                true => Affinity::Before,
                false => Affinity::After,
            },
        }
    }
}

/// The line that is being written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Line {
    /// There is none.
    Ended,
    Text,
    /// It is a display formula, and nothing can be added to it.
    Formula,
}

struct Builder<'a> {
    source: &'a str,
    body: &'a Body,
    mode: Mode,
    reveal: &'a Reveal,
    only: Option<Range<u32>>,
    /// Of the last line that is source and has syntax before its text: how many
    /// bytes.
    prefix: usize,
    out: Shown,
    style: Style,
    line: Line,
    /// The piece of a line ending, and what it becomes if something follows in
    /// the block. If not, it shows nothing.
    waiting: Option<(usize, char)>,
}

impl Builder<'_> {
    fn block(&mut self, around: &mut Around<'_>) {
        let len = self.body.len as usize;
        let is_source = *self.reveal == Reveal::All;
        self.out.base = match self.body.kind {
            _ if self.mode == Mode::Source => Base::Code,
            Kind::Heading { level } => Base::Heading(level),
            Kind::Math | Kind::Table { .. } if is_source => Base::Code,
            Kind::Blank { .. }
            | Kind::Paragraph
            | Kind::Rule
            | Kind::AlertMarker
            | Kind::Math
            | Kind::Table { .. } => Base::Text,
            Kind::Code { .. }
            | Kind::Html
            | Kind::Definition
            | Kind::FrontMatter
            | Kind::Source => Base::Code,
        };
        if let Some(only) = self.only.clone() {
            let only = only.start as usize..only.end as usize;
            self.nothing(0..only.start);
            self.spans(only.clone(), around);
            return self.nothing(only.end..len);
        }
        match self.body.kind {
            Kind::Blank { lines } => self.blank(lines),
            _ if self.mode == Mode::Source => self.literal(0..len, Break::Line),
            Kind::Source => self.literal(0..len, Break::Line),
            Kind::Math | Kind::Table { .. } if is_source => self.literal(0..len, Break::Line),
            Kind::Table { .. } => self.table(around),
            Kind::AlertMarker if is_source => {
                let start = self.source.find('[').unwrap_or(0);
                self.source(0..start, What::Hidden, None);
                self.source(start..len, What::Hidden, None);
            }
            Kind::AlertMarker => self.alert(around),
            Kind::Html | Kind::Definition | Kind::FrontMatter => {
                self.style = Style::FAINT;
                self.spans(0..len, around);
                self.links();
            }
            Kind::Code {
                fence: Fence::Mermaid,
                ..
            } if !is_source => self.diagram(around),
            Kind::Paragraph
            | Kind::Heading { .. }
            | Kind::Code { .. }
            | Kind::Math
            | Kind::Rule => {
                self.spans(0..len, around);
                self.links();
            }
        }
    }

    fn blank(&mut self, lines: u32) {
        let mut at = 0;
        for _ in 0..lines {
            let (content, end) = self.line_at(at, self.source.len());
            let text = &self.source[content.clone()];
            if self.mode == Mode::Source {
                self.text(content.clone());
            } else if !text.is_empty() && self.reveal.at(at as u32).0 {
                self.style = Style::FAINT;
                // Up to the blank behind the last marker, so that one sees where
                // more blanks go.
                let marks = text.trim_end_matches([' ', '\t']).len();
                let blank = usize::from(marks > 0 && marks < text.len());
                self.hanging(at..at + marks + blank);
                self.text(at + marks + blank..content.end);
            } else {
                self.nothing(content.clone());
            }
            if end > content.end {
                self.line_break(content.end..end, Break::Line);
            } else if self.line == Line::Ended {
                // The last line of the document.
                self.empty(end);
            }
            at = end;
        }
    }

    /// The content of the source line at `at`, up to `end`, and where the next
    /// line starts.
    fn line_at(&self, at: usize, end: usize) -> (Range<usize>, usize) {
        let rest = &self.source[at..end];
        let content = rest.find(['\n', '\r']).unwrap_or(rest.len());
        let ending = match rest.as_bytes()[content..] {
            [] => 0,
            [b'\r', b'\n', ..] => 2,
            _ => 1,
        };
        (at..at + content, at + content + ending)
    }

    /// Shows `range` as it is written. Its line endings are breaks of `kind`.
    fn literal(&mut self, range: Range<usize>, kind: Break) {
        let mut at = range.start;
        while at < range.end {
            let (content, end) = self.line_at(at, range.end);
            // NUL is shown as in a paragraph.
            let mut from = content.start;
            for (nul, _) in self.source[content.clone()].match_indices('\0') {
                let nul = content.start + nul;
                self.text(from..nul);
                self.whole(nul..nul + 1, "\u{fffd}");
                from = nul + 1;
            }
            self.text(from..content.end);
            if end > content.end {
                self.line_break(content.end..end, kind);
            }
            at = end;
        }
    }

    /// Shows `range` in a part that is source. `task` is where the box of one is
    /// in it.
    fn source(&mut self, range: Range<usize>, what: What, task: Option<usize>) {
        let faint = self.style.with(Style::FAINT);
        let style = match what {
            What::Hidden | What::Comment | What::Break(_) => faint,
            What::Math { .. } => self.style.with(Style::CODE),
            What::Footnote { .. } => self.style.with(Style::LINK),
            What::Text | What::Decoded(_) | What::Nul => self.style,
        };
        let hangs = matches!(
            self.body.kind,
            Kind::Paragraph | Kind::Heading { .. } | Kind::AlertMarker
        );
        let mut at = range.start;
        while at < range.end {
            let (content, end) = self.line_at(at, range.end);
            let before = self.source.as_bytes()[..at].last();
            if hangs && matches!(before, None | Some(b'\n' | b'\r')) {
                let bytes = if what == What::Hidden && at == range.start {
                    self.prefix = task.unwrap_or(content.end) - at;
                    self.prefix
                } else {
                    // The start of a line inside of a formula or a comment.
                    let text = &self.source[content];
                    let rest = text.trim_start_matches([' ', '\t', '>']);
                    (text.len() - rest.len()).min(self.prefix)
                };
                self.style = faint;
                self.hanging(at..at + bytes);
                at += bytes;
            }
            self.style = style;
            self.literal(at..end, Break::Line);
            at = end;
        }
    }

    /// Shows the start of a line, which hangs.
    fn hanging(&mut self, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        self.literal(range, Break::Line);
        let unit = self.out.units.last_mut().expect("has the text");
        unit.hang = self.out.text.len() as u32 - unit.shown.start;
    }

    fn alert(&mut self, around: &mut Around<'_>) {
        let alert = self.body.path.iter().find_map(|c| match c.kind {
            Within::Quote { alert } => alert,
            _ => None,
        });
        let title = &around.alerts[match alert {
            None | Some(Alert::Note) => 0,
            Some(Alert::Tip) => 1,
            Some(Alert::Important) => 2,
            Some(Alert::Warning) => 3,
            Some(Alert::Caution) => 4,
        }];
        let start = self.source.find('[').unwrap_or(0);
        let end = self.source.find(']').map_or(start, |end| end + 1);
        self.style = Style::STRONG;
        self.nothing(0..start);
        self.whole(start..end, title);
        self.nothing(end..self.source.len());
    }

    /// Shows the cells of a table, each as units of its own.
    fn table(&mut self, around: &mut Around<'_>) {
        let marks = self.body.marks.iter();
        let count = |kind: fn(&MarkKind) -> bool| marks.clone().filter(|m| kind(&m.kind)).count();
        let rows = count(|kind| matches!(kind, MarkKind::Row { .. })).max(1);
        let mut table = Cells {
            columns: count(|kind| matches!(kind, MarkKind::Cell { .. })) / rows,
            cells: Vec::new(),
        };
        let mut at = 0;
        for mark in marks {
            let align = match mark.kind {
                MarkKind::Row { header } => {
                    self.style = if header {
                        Style::STRONG
                    } else {
                        Style::default()
                    };
                    continue;
                }
                MarkKind::Cell { align } => align,
                _ => continue,
            };
            let (start, end) = (mark.start as usize, mark.end as usize);
            let units = self.out.units.len();
            let is_first = table.cells.len().is_multiple_of(table.columns);
            // One that the source does not have is where the last one ends.
            if is_first || start != at || end != at {
                self.between(at..start, is_first);
                self.cell(start..end, around);
                at = end;
            }
            let units = units..self.out.units.len();
            table.cells.push(Cell { align, units });
        }
        self.nothing(at..self.source.len());
        self.links();
        self.out.table = table;
    }

    /// Skips what is between two cells. The start of a line belongs to the cell
    /// behind it.
    fn between(&mut self, range: Range<usize>, is_first: bool) {
        let mut at = range.start;
        if !self.out.units.is_empty() {
            let line = self.source[range.clone()].rfind(['\n', '\r']);
            at = match line {
                Some(line) if is_first => range.start + line + 1,
                _ => range.end,
            };
            self.piece(range.start, Way::Whole);
            self.out.text.push('\n');
        }
        self.nothing(at..range.end);
    }

    fn cell(&mut self, range: Range<usize>, around: &mut Around<'_>) {
        let units = self.out.units.len();
        let text = &self.source[range.clone()];
        let plain = self.style;
        let mut at = range.start;
        if !text.is_empty() && self.reveal.at(at as u32).0 {
            let blanks = text.len() - text.trim_start_matches([' ', '\t']).len();
            self.style = plain.with(Style::FAINT);
            self.hanging(at..at + blanks);
            self.style = plain;
            at += blanks;
        }
        self.spans(at..range.end, around);
        self.style = plain;
        if self.out.units.len() == units {
            self.empty(range.start + text.len() / 2);
        }
        // A break at its end shows nothing.
        self.waiting = None;
        self.line = Line::Ended;
    }

    fn diagram(&mut self, around: &mut Around<'_>) {
        let len = self.source.len();
        let mut text = String::new();
        for (range, what) in self.body.spans() {
            self.body.display(self.source, range, what, &mut text);
        }
        if text.trim().is_empty() {
            return self.spans(0..len, around);
        }
        let seen = (around.external)(Of::Diagram(&text));
        let end = self.source.trim_end_matches(['\n', '\r']).len();
        match seen.look {
            State::Open | State::Ready(_) => {
                self.out.base = Base::Text;
                self.whole(0..end, OBJECT.encode_utf8(&mut [0; 4]));
                self.object(0..end, Thing::Diagram(seen));
                let unit = self.out.units.last_mut().expect("just written");
                unit.alone = Some(0);
                self.end();
                self.line = Line::Formula;
                self.nothing(end..len);
            }
            State::Failed | State::Blocked => {
                if seen.look == State::Failed {
                    self.style = Style::ERROR;
                }
                self.spans(0..len, around);
                self.out.objects.push(Object {
                    source: 0..end as u32,
                    shown: 0..self.out.text.len() as u32,
                    thing: Thing::Diagram(seen),
                });
            }
        }
    }

    /// Shows an image: its box, or as text what one can know of it.
    fn image(&mut self, range: Range<usize>, url: Str, around: &mut Around<'_>) {
        let target = self.body.get(url);
        let seen = (around.external)(Of::Image(target));
        let style = self.style;
        match seen.look {
            State::Open | State::Ready(_) => {
                self.whole(range.clone(), OBJECT.encode_utf8(&mut [0; 4]));
            }
            State::Failed => {
                self.style = style.with(Style::ERROR);
                let text = line_of(&self.source[range.clone()]);
                self.whole(range.clone(), &format!("{ISOLATE}{text}{END}"));
            }
            State::Blocked => {
                let mut text = String::new();
                for (own, what) in self.body.spans_from(range.start) {
                    let own = own.start.max(range.start)..own.end.min(range.end);
                    if own.is_empty() {
                        break;
                    }
                    self.body.display(self.source, own, what, &mut text);
                }
                let mut text = line_of(&text);
                let address = line_of(target);
                if !(text.is_empty() || address.is_empty()) {
                    text.push(' ');
                }
                if text.is_empty() && address.is_empty() {
                    return self.nothing(range);
                }
                text.insert(0, ISOLATE);
                let faint = text.len();
                text.push_str(&address);
                text.push(END);
                self.whole(range.clone(), &text);
                if !address.is_empty() {
                    // It is one piece, and its end has another look.
                    let start = (self.out.text.len() - text.len() + faint) as u32;
                    let style = style.with(Style::FAINT);
                    self.out.looks.push(Look { start, style });
                }
            }
        }
        self.object(range, Thing::Image(seen));
    }

    /// Shows the part `within` of the source. No text goes beyond it.
    fn spans(&mut self, within: Range<usize>, around: &mut Around<'_>) {
        let body = self.body;
        let from = |start: u32| (start as usize) < within.start;
        let first = body.marks.partition_point(|m| from(m.start));
        let mut marks = body.marks[first..].iter().peekable();
        // The marks around, with the style inside of each.
        let mut open: Vec<(Mark, Style)> = Vec::new();
        let plain = self.style;
        // An image can end inside of a span.
        let mut at = within.start;
        for (range, what) in body.spans_from(within.start) {
            if range.start >= within.end {
                break;
            }
            let range = range.start.max(at)..range.end.min(within.end);
            if range.is_empty() {
                continue;
            }
            let start = range.start as u32;
            at = range.end;
            // Every line is source or not. Only hidden syntax can go on from one
            // into the next. What it hides begins with it or inside of it.
            let (is_source, _) = self.reveal.at(start);
            if what == What::Hidden {
                let mut from = range.start;
                while from < range.end {
                    let (is_source, until) = self.reveal.at(from as u32);
                    let end = range.end.min(until as usize);
                    let next = marks.next_if(|m| (m.start as usize) < end);
                    self.style = plain;
                    match next.map(|m| (m.kind, m.start as usize..m.end as usize)) {
                        Some((MarkKind::Task, task)) if is_source => {
                            self.source(from..end, what, Some(task.start));
                            from = end;
                        }
                        Some((MarkKind::Task, task)) => {
                            self.nothing(from..task.start);
                            self.task(task.clone());
                            from = task.end;
                        }
                        Some((MarkKind::Image { url, .. }, image)) if !is_source => {
                            self.nothing(from..image.start);
                            enter(&mut open, image.start as u32);
                            self.style = open.last().map_or(plain, |o| o.1);
                            self.image(image.clone(), url, around);
                            // Its text is in it.
                            while marks.next_if(|m| (m.start as usize) < image.end).is_some() {}
                            from = image.end;
                        }
                        Some(_) => {
                            let mark = next.expect("matched");
                            enter(&mut open, mark.start);
                            let around = open.last().map_or(plain, |o| o.1);
                            open.push((*mark, around.with(style_of(mark.kind))));
                        }
                        None => {
                            match is_source {
                                true => self.source(from..end, what, None),
                                false => self.nothing(from..end),
                            }
                            from = end;
                        }
                    }
                }
                at = from;
                continue;
            }
            while let Some(mark) = marks.next_if(|m| m.start <= start) {
                enter(&mut open, mark.start);
                let around = open.last().map_or(plain, |o| o.1);
                open.push((*mark, around.with(style_of(mark.kind))));
            }
            enter(&mut open, start);
            self.style = open.last().map_or(plain, |o| o.1);
            if is_source {
                self.source(range, what, None);
                continue;
            }
            match what {
                What::Text => self.text(range),
                What::Decoded(s) => self.whole(range, body.get(s)),
                What::Nul => self.whole(range, "\u{fffd}"),
                What::Hidden | What::Comment => self.nothing(range),
                What::Break(kind) => self.line_break(range, kind),
                What::Math { display, tex } => {
                    let formula = (around.formula)(start, body.get(tex), display);
                    self.formula(range, formula, display);
                }
                What::Footnote { number, .. } => {
                    self.style = self.style.with(Style::RAISED).with(Style::LINK);
                    self.whole(range.clone(), &number.to_string());
                    self.object(range, Thing::Footnote);
                }
            }
        }
    }

    /// The links, when everything is shown.
    fn links(&mut self) {
        let mut in_images = self.body.in_images();
        for mark in &self.body.marks {
            if let MarkKind::Link { url, .. } = mark.kind
                && !in_images(mark.start)
            {
                let source = mark.start..mark.end;
                let shown = self.out.cover(source.clone());
                if !shown.is_empty() {
                    self.out.links.push(Link { source, shown, url });
                }
            }
        }
    }

    fn task(&mut self, range: Range<usize>) {
        let checked = self.body.path.iter().rev().find_map(|c| match c.kind {
            Within::Item { task, .. } => task,
            _ => None,
        });
        let checked = checked == Some(true);
        self.style = Style::default();
        self.whole(range.clone(), OBJECT.encode_utf8(&mut [0; 4]));
        self.object(range, Thing::TaskBox { checked });
    }

    fn formula(&mut self, range: Range<usize>, formula: Arc<Formula>, display: bool) {
        if matches!(formula.state, math::State::Blank | math::State::Failed) {
            // As it is written, in the type of code.
            match self.body.kind {
                Kind::Math => self.out.base = Base::Code,
                _ => self.style = self.style.with(Style::CODE),
            }
            if formula.state == math::State::Failed {
                self.style = self.style.with(Style::ERROR);
            }
            let kind = if display { Break::Line } else { Break::Soft };
            return self.literal(range, kind);
        }
        if display {
            self.end();
        }
        self.whole(range.clone(), OBJECT.encode_utf8(&mut [0; 4]));
        self.object(range, Thing::Formula(formula));
        if display {
            let unit = self.out.units.last_mut().expect("just written");
            unit.alone = Some(self.out.objects.len() as u32 - 1);
            self.end();
            self.line = Line::Formula;
        }
    }

    /// The last piece stands for the object in `source`.
    fn object(&mut self, source: Range<usize>, thing: Thing) {
        let piece = self.out.pieces.last().expect("just written");
        self.out.objects.push(Object {
            source: source.start as u32..source.end as u32,
            shown: piece.shown..self.out.text.len() as u32,
            thing,
        });
    }

    fn piece(&mut self, source: usize, way: Way) {
        self.out.pieces.push(Piece {
            source: source as u32,
            shown: self.out.text.len() as u32,
            way,
        });
    }

    fn nothing(&mut self, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        let last = self.out.pieces.len().wrapping_sub(1);
        let is_waiting = self.waiting.is_some_and(|w| w.0 == last);
        if is_waiting || self.out.pieces.last().is_none_or(|p| p.way != Way::Nothing) {
            self.piece(range.start, Way::Nothing);
        }
    }

    fn text(&mut self, mut range: Range<usize>) {
        if self.line == Line::Formula {
            // TeX has no blank behind a display formula.
            let text = &self.source[range.clone()];
            let blanks = text.len() - text.trim_start_matches([' ', '\t']).len();
            self.nothing(range.start..range.start + blanks);
            range.start += blanks;
        }
        if range.is_empty() {
            return;
        }
        self.open(self.source[range.clone()].chars().next());
        self.piece(range.start, Way::Same);
        self.out.text.push_str(&self.source[range]);
        self.close();
    }

    fn whole(&mut self, range: Range<usize>, text: &str) {
        if text.is_empty() || range.is_empty() {
            return self.nothing(range);
        }
        self.open(text.chars().next());
        self.piece(range.start, Way::Whole);
        self.out.text.push_str(text);
        self.close();
    }

    /// Before something visible: writes the line ending that waits, and begins a
    /// unit and a style if they are new.
    fn open(&mut self, first: Option<char>) {
        // At a soft break both sides are known only here. Formatting,
        // comments and link syntax between the visible signs do not count.
        if matches!(self.waiting, Some((_, ' ')))
            && first.is_some_and(han)
            && self
                .out
                .text
                .graphemes(true)
                .next_back()
                .and_then(|g| g.chars().next())
                .is_some_and(han)
        {
            self.waiting = None;
        }
        self.write_waiting();
        let start = self.out.text.len() as u32;
        if self.line != Line::Text {
            self.unit(start as usize, 0);
            self.line = Line::Text;
        }
        if self.out.looks.last().is_none_or(|l| l.style != self.style) {
            let style = self.style;
            self.out.looks.push(Look { start, style });
        }
    }

    /// After something visible: the unit has it now.
    fn close(&mut self) {
        let unit = self.out.units.last_mut().expect("begun by `open`");
        unit.shown.end = self.out.text.len() as u32;
    }

    fn unit(&mut self, start: usize, home: usize) {
        self.out.units.push(Unit {
            shown: start as u32..start as u32,
            alone: None,
            home: home as u32,
            hang: 0,
        });
    }

    fn write_waiting(&mut self) {
        let Some((at, c)) = self.waiting.take() else {
            return;
        };
        self.out.text.push(c);
        self.out.pieces[at].way = Way::Whole;
        for piece in &mut self.out.pieces[at + 1..] {
            piece.shown += 1;
        }
        // A blank belongs to its line.
        if self.line == Line::Text {
            self.close();
        }
    }

    /// An empty line whose place in the source is `home`.
    fn empty(&mut self, home: usize) {
        self.write_waiting();
        self.unit(self.out.text.len(), home);
    }

    /// Ends the line that is being written, if there is one.
    fn end(&mut self) {
        if self.line == Line::Text {
            // A blank that waits is at the end.
            self.waiting = None;
        }
        self.line = Line::Ended;
    }

    fn line_break(&mut self, range: Range<usize>, kind: Break) {
        let becomes = match (kind, self.line, self.mode) {
            // The line has ended already, by `<br>`, or had only a comment.
            (Break::Soft, Line::Ended, _) | (Break::Soft, Line::Formula, Mode::Preview) => None,
            (Break::Soft, Line::Text, Mode::Preview) => self.waiting.is_none().then_some(' '),
            (Break::Hard | Break::Tag | Break::Line, Line::Ended, _) => {
                self.empty(range.start);
                Some('\n')
            }
            _ => {
                self.end();
                Some('\n')
            }
        };
        let Some(c) = becomes else {
            return self.nothing(range);
        };
        self.piece(range.start, Way::Nothing);
        self.waiting = Some((self.out.pieces.len() - 1, c));
    }

    fn finish(&mut self) {
        if self.out.units.is_empty() {
            // Everything is hidden. The end of the first line is its place.
            let (content, _) = self.line_at(0, self.source.len());
            self.empty(content.end);
        }
    }
}

/// Unicode 17.0, Script=Han. The punctuation of Script=Common and
/// neighbouring scripts keep their ordinary soft break.
fn han(c: char) -> bool {
    matches!(c as u32, 0x2e80..=0x2e99 | 0x2e9b..=0x2ef3 | 0x2f00..=0x2fd5 |
        0x3005 | 0x3007 | 0x3021..=0x3029 | 0x3038..=0x303b |
        0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfa6d | 0xfa70..=0xfad9 |
        0x16fe2..=0x16fe3 | 0x16ff0..=0x16ff6 | 0x20000..=0x2a6df |
        0x2a700..=0x2b81d | 0x2b820..=0x2cead | 0x2ceb0..=0x2ebe0 |
        0x2ebf0..=0x2ee5d | 0x2f800..=0x2fa1d | 0x30000..=0x3134a | 0x31350..=0x33479)
}

/// Leaves the marks that end before `at` or there.
fn enter(open: &mut Vec<(Mark, Style)>, at: u32) {
    while open.pop_if(|(mark, _)| mark.end <= at).is_some() {}
}

/// `text` in one line, and not more of it than anybody reads: an image can be
/// written as megabytes of `data:`. It stands in an isolation, so it has none of
/// the signs that begin or end one, or that set a direction by themselves.
fn line_of(text: &str) -> String {
    let end = text.char_indices().nth(LONGEST).map_or(text.len(), |c| c.0);
    let is_sign = |c: &char| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let line = text[..end].chars().filter(|c| !is_sign(c));
    let line = line.map(|c| if c.is_control() { ' ' } else { c });
    line.chain((end < text.len()).then_some('…')).collect()
}

fn style_of(mark: MarkKind) -> Style {
    match mark {
        MarkKind::Emph => Style::SLANTED,
        MarkKind::Strong => Style::STRONG,
        MarkKind::Strike => Style::STRIKE,
        MarkKind::Code => Style::CODE,
        MarkKind::Html => Style::CODE.with(Style::FAINT),
        MarkKind::Link { .. } => Style::LINK,
        MarkKind::Image { .. } | MarkKind::Task | MarkKind::Row { .. } | MarkKind::Cell { .. } => {
            Style::default()
        }
    }
}
