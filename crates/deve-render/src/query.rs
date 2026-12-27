//! Questions about what a view shows.
//!
//! The functions of `View` find a place and say which block they miss. `Layout`
//! gives the answers their public form.

use std::{ops::Range, sync::Arc};

use crate::{
    block::{Laid, Units, units},
    changes::{Affinity, Pos},
    document::Document,
    externals::ExternalId,
    frame::Stamp,
    geometry::{Point, Rect},
    pages::{Map, Page, Part},
    preview::{Picture, PreviewState},
    shown::Thing,
    stops::Stop,
    target::TargetClass,
    view::View,
};

/// Why a question about a place has no answer.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum QueryError {
    /// A block that it depends on is not laid out. [`View::prepare`] does that,
    /// and the same question then has an answer.
    #[error("a block is not laid out")]
    NotLaidOut(Need),
    /// The requested breaks need more work. Call [`View::advance`] and
    /// then [`View::update`].
    #[error("this page has not been broken yet")]
    NotBroken,
    /// The offset is outside of the text or inside of a character, or the
    /// document shows nothing at all.
    #[error("there is no such place")]
    NoSuchPlace,
}

/// A question that has no answer yet, for [`View::prepare`].
#[derive(Clone, Debug, PartialEq)]
pub struct Need {
    stamp: Stamp,
    question: Question,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Question {
    /// Of `snap`, `caret`, `line`, `passage` and `beside`.
    Spot(Pos),
    Step(Pos, Step),
    Page(u32),
}

impl Need {
    pub(crate) fn stamp(&self) -> &Stamp {
        &self.stamp
    }

    /// A known page needs exactly the blocks of its pieces.
    pub(crate) fn page(&self) -> Option<u32> {
        match self.question {
            Question::Page(number) => Some(number),
            _ => None,
        }
    }

    /// The next block that has to be laid out for an answer.
    pub(crate) fn missing(&self, view: &View) -> Option<usize> {
        let answer = match self.question {
            Question::Spot(at) => view.spot(at),
            Question::Step(from, step) => view.step(from, step),
            Question::Page(_) => return None,
        };
        match answer {
            Err(Miss::Block(block)) => Some(block),
            Ok(_) | Err(Miss::Nowhere) => None,
        }
    }
}

/// A movement of a caret.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    /// To the next place at the left, as seen on screen.
    Left,
    /// To the next place at the right, as seen on screen.
    Right,
    /// To the place before it in the text.
    Previous,
    /// To the place after it in the text.
    Next,
    /// To the line above. On the first line, to its start.
    Up {
        /// The [`Caret::x`] from before the first of these movements.
        x: f32,
    },
    /// To the line below. On the last line, to its end.
    Down {
        /// The [`Caret::x`] from before the first of these movements.
        x: f32,
    },
    /// To the start of the line on screen.
    LineStart,
    /// To the end of the line on screen.
    LineEnd,
}

/// Where a caret is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Caret {
    /// In the viewport, without a width.
    pub rect: Rect,
    /// From the left edge of the text area, for [`Step::Up`] and [`Step::Down`].
    pub x: f32,
    /// Whether no estimate lies between it and the screen.
    pub exact: bool,
}

/// A line on screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Line<'a> {
    /// The source of what it shows. It has all of a replacement that goes on in
    /// another line.
    pub range: Range<usize>,
    /// From where its text begins to where it ends, in the viewport.
    pub rect: Rect,
    /// What it shows. U+FFFC stands for a formula, an image, a diagram and the box
    /// of a task.
    pub text: &'a str,
}

/// Displayed text up to where it ends hard: a line, a paragraph that flows, or one
/// of these in a cell of a table, however many rows it has. For all that goes by
/// what a text shows and not by its source, such as words.
#[derive(Clone, Copy)]
pub struct Passage<'a> {
    /// In the order of the text, with U+FFFC as in [`Line::text`].
    pub text: &'a str,
    /// Where the place that was asked for is in it, in bytes.
    pub at: usize,
    laid: &'a Laid,
    unit: usize,
    /// Where the block begins in the source.
    block: usize,
}

impl Passage<'_> {
    /// The places at both ends of a part of the text, given in bytes. An end inside
    /// of a replacement, or of a grapheme, goes on to the end of that.
    ///
    /// The first one belongs to what follows it, and the second one to what
    /// precedes it, but at the ends of the text, where there is only one side. So
    /// hidden syntax beside the part is not between them. A range is cut to the
    /// text, and one that ends before it begins is empty at its start.
    #[must_use]
    pub fn places(&self, range: Range<usize>) -> [Pos; 2] {
        let start = range.start.min(self.text.len());
        let end = range.end.clamp(start, self.text.len());
        let from = self.laid.shown.units[self.unit].shown.start;
        let part = from + start as u32..from + end as u32;
        self.laid.around(self.unit, &part).map(|at| Pos {
            offset: self.block + at.offset,
            ..at
        })
    }
}

/// Something in place of text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Object {
    /// Its source, with its delimiters.
    pub range: Range<usize>,
    /// What it is.
    pub kind: ObjectKind,
}

/// The kinds of [`Object`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectKind {
    /// A formula, in a line or on its own.
    Formula,
    /// The box of a task.
    TaskBox {
        /// Whether it is done.
        checked: bool,
    },
    /// The number of a footnote.
    Footnote,
    /// An image, or the text in its place.
    Image(ExternalId),
    /// A Mermaid diagram, or its source.
    Diagram(ExternalId),
}

/// What something looks like, beside its source.
#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    /// Its source.
    pub range: Range<usize>,
    /// The space that it takes, in the viewport.
    pub rect: Rect,
    /// Whether it shows that source.
    pub state: PreviewState,
}

/// A link on one line. The host decides what it does.
#[derive(Clone, Debug, PartialEq)]
pub struct Link<'a> {
    /// The source of all of it. For one inside of a formula, that of the formula.
    pub range: Range<usize>,
    /// What may be done with it.
    pub class: TargetClass,
    /// Where it leads.
    pub target: &'a str,
    /// The part that is on this line, in the viewport.
    pub rect: Rect,
}

/// What is at a point.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit<'a> {
    /// The nearest place, on the side of the character that was hit.
    pub at: Pos,
    /// What is there in place of text.
    pub object: Option<Object>,
    /// The innermost link there.
    pub link: Option<Link<'a>>,
}

/// Why a question has no answer yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Miss {
    /// This block has to be laid out.
    Block(usize),
    /// There is no answer.
    Nowhere,
}

/// A stop in the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Spot {
    pub block: usize,
    pub stop: Stop,
}

/// What is at a point: the nearest stop, and the row and the cell that were hit.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Found {
    pub spot: Spot,
    pub row: usize,
    pub cell: Option<usize>,
}

impl View {
    /// The layout of a block. It has no lines if the block shows nothing.
    fn look(&self, block: usize) -> Result<&Arc<Laid>, Miss> {
        self.laid(block).ok_or(Miss::Block(block))
    }

    /// A measured paragraph gap has no stops. It can have height in the
    /// continuous column even when pagination suppresses it at a break.
    fn is_gap(&self, block: usize) -> bool {
        self.sheets.as_ref().is_some_and(|s| s.breaks.is_gap(block))
    }

    /// The next block with a line, below `block` or above it. O(log blocks) for
    /// each block that has a height and no line.
    fn next_lines(&self, mut block: usize, below: bool) -> Result<Option<usize>, Miss> {
        loop {
            let next = match below {
                true => self.heights().below(block),
                false => self.heights().above(block),
            };
            let Some(next) = next else { return Ok(None) };
            if !self.is_gap(next) && !self.look(next)?.lines.is_empty() {
                return Ok(Some(next));
            }
            block = next;
        }
    }

    /// The nearest stop to a place, on the side of its affinity if there is one.
    pub(crate) fn spot(&self, at: Pos) -> Result<Spot, Miss> {
        if self.slots().is_empty() {
            return Err(Miss::Nowhere);
        }
        let block = self.block_at(at.offset);
        // One without height shows nothing, and that is known without a layout.
        if self.heights().get(block).height > 0 && !self.is_gap(block) {
            let laid = self.look(block)?;
            if !laid.lines.is_empty() {
                let offset = at.offset - self.slots()[block].at as usize;
                let stop = laid.stop(Pos { offset, ..at });
                return Ok(Spot { block, stop });
            }
        }
        let is_after = at.affinity == Affinity::After;
        for below in [is_after, !is_after] {
            if let Some(spot) = self.enter(block, below)? {
                return Ok(spot);
            }
        }
        Err(Miss::Nowhere)
    }

    /// The first stop below a block, or the last one above it.
    fn enter(&self, block: usize, below: bool) -> Result<Option<Spot>, Miss> {
        let Some(block) = self.next_lines(block, below)? else {
            return Ok(None);
        };
        let laid = self.look(block)?;
        let stop = if below { laid.first() } else { laid.last() };
        Ok(stop.map(|stop| Spot { block, stop }))
    }

    /// The name of a stop. Its block is laid out.
    pub(crate) fn name(&self, spot: Spot) -> Pos {
        let at = self.slots()[spot.block].at as usize;
        let name = self.laid(spot.block).map(|laid| laid.name(spot.stop));
        let name = name.unwrap_or(Pos {
            offset: 0,
            affinity: Affinity::After,
        });
        Pos {
            offset: at + name.offset,
            ..name
        }
    }

    pub(crate) fn step(&self, from: Pos, step: Step) -> Result<Spot, Miss> {
        let from = self.spot(from)?;
        let Spot { block, stop } = from;
        let laid = self.look(block)?;
        let row = laid.row_of(stop);
        let within = |stop| Spot { block, stop };
        let [start, end] = laid.row_ends(row);
        Ok(match step {
            Step::Next | Step::Previous => return self.along(from, step == Step::Next),
            Step::LineStart => within(start),
            Step::LineEnd => within(end),
            Step::Up { x } | Step::Down { x } => {
                let is_down = matches!(step, Step::Down { .. });
                let mut at = (block, row);
                loop {
                    let Some(next) = self.next_row(at.0, at.1, x, is_down)? else {
                        break within(if is_down { end } else { start });
                    };
                    let laid = self.look(next.0)?;
                    let (stop, _) = laid.hit(next.1, x);
                    // Not back to where it came from, if the row has no stop.
                    let there = (next.0, laid.row_of(stop));
                    if there != (block, row) && (there > (block, row)) == is_down {
                        break Spot {
                            block: next.0,
                            stop,
                        };
                    }
                    at = next;
                }
            }
            Step::Left | Step::Right => {
                let to_right = step == Step::Right;
                if let Some(stop) = laid.beside(row, Some(stop), to_right) {
                    return Ok(within(stop));
                }
                let rows = &laid.sheet.rows;
                // In a text from right to left, the text goes on at the left.
                let is_next = to_right != rows[row].rtl;
                let next = |row: usize| match is_next {
                    true => rows[row].soft.then_some(row + 1),
                    false => row.checked_sub(1).filter(|row| rows[*row].soft),
                };
                // Into the next row of the same text it crosses a character, since
                // both rows meet in one stop.
                let mut others = std::iter::successors(next(row), |row| next(*row));
                let crossed = others.find_map(|row| laid.beside(row, None, to_right));
                if let Some(stop) = crossed {
                    return Ok(within(stop));
                }
                // It leaves the text at this end, wherever it stood in it.
                let end = within(laid.end(stop, is_next));
                let next = self.along(end, is_next)?;
                if next == end { from } else { next }
            }
        })
    }

    /// The next or the last stop in the text; the same one at its ends.
    fn along(&self, from: Spot, is_next: bool) -> Result<Spot, Miss> {
        let laid = self.look(from.block)?;
        let stop = match is_next {
            true => laid.after(from.stop.at),
            false => laid.before(from.stop.at),
        };
        if let Some(stop) = stop {
            return Ok(Spot { stop, ..from });
        }
        Ok(self.enter(from.block, is_next)?.unwrap_or(from))
    }

    fn next_row(
        &self,
        block: usize,
        row: usize,
        x: f32,
        is_down: bool,
    ) -> Result<Option<(usize, usize)>, Miss> {
        if let Some(row) = self.look(block)?.next_row(row, x, is_down) {
            return Ok(Some((block, row)));
        }
        let Some(next) = self.next_lines(block, is_down)? else {
            return Ok(None);
        };
        Ok(Some((next, self.look(next)?.outer_row(x, is_down))))
    }

    /// The nearest line to `point` on the screen, and there the nearest stop.
    /// `None` if there is no line at all.
    pub(crate) fn hit(&self, point: Point) -> Option<Found> {
        if let Some(s) = &self.sheets {
            // A page margin belongs to the closest text area. Within it
            // use the same vertical search and cell choice as in Scroll.
            let distance = |Part { block, map }: Part, point: Point| {
                let laid = self.laid(block).filter(|laid| !laid.lines.is_empty())?;
                let (x, y) = map.local(point);
                let row = laid.row_at(x, y.clamp(map.start, map.end - 1));
                let line = laid.lines[row];
                if !(map.start..map.end).contains(&line.top) {
                    return None;
                }
                let gap = |n: f32, a: f32, b: f32| f64::from(n - n.clamp(a, b));
                let dx = gap(point.x(), map.x, map.left(s.paper.width()));
                let dy = gap(point.y(), map.at(line.top), map.at(line.top + line.height));
                let (stop, cell) = laid.hit(row, x);
                Some((
                    dx * dx + dy * dy,
                    !(map.at(line.top)..map.at(line.top + line.height)).contains(&point.y()),
                    Found {
                        spot: Spot { block, stop },
                        row,
                        cell,
                    },
                ))
            };
            let nearest = |parts: &mut dyn Iterator<Item = Part>, point: Point| {
                parts
                    .filter_map(|part| distance(part, point))
                    .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
                    .map(|p| p.2)
            };
            // The sheets on screen can be without a line, and there can be none. What is
            // laid out has the nearest line for each point on the screen.
            let edge = |at: f32, size: f32| at.clamp(0.0, size.max(0.0));
            let (width, height) = (s.viewport.width(), s.viewport.height());
            let inside = Point::new(edge(point.x(), width), edge(point.y(), height));
            return nearest(&mut s.visible().flat_map(|n| s.parts(n, false)), point).or_else(
                || {
                    let mut near = s.near().flat_map(|n| s.parts(n, false));
                    nearest(&mut near, inside.unwrap_or(point))
                },
            );
        }
        let y = units(point.y()).clamp(0, self.screen()) + self.top();
        let x = point.x() - self.left();
        let total = self.heights().total().height;
        let block = self.heights().at(y.clamp(0, (total - 1).max(0)))?;
        // How far a block with lines is from the point.
        let away = |block: usize| {
            let laid = self.laid(block).filter(|laid| !laid.lines.is_empty())?;
            let y = y - self.heights().before(block).height;
            let away = (-y).max(y - laid.height).max(0);
            Some((away, block, laid.row_at(x, y)))
        };
        let here = away(block);
        let found = here.or_else(|| {
            let near = [true, false].map(|below| self.next_lines(block, below).ok().flatten());
            near.into_iter().flatten().filter_map(away).min()
        });
        let (_, block, row) = found?;
        let (stop, cell) = self.laid(block)?.hit(row, x);
        Some(Found {
            spot: Spot { block, stop },
            row,
            cell,
        })
    }
}

fn preview((picture, rect): (&Picture, Rect)) -> Option<Preview> {
    Some(Preview {
        range: picture.place.range(),
        rect,
        state: picture.state()?,
    })
}

/// What a view shows, to be asked about places in the text and on screen.
///
/// All rectangles and points are in the viewport, and in logical units. No
/// question lays out a block: [`QueryError::NotLaidOut`] says that one is
/// missing.
#[derive(Clone, Copy)]
pub struct Layout<'a> {
    view: &'a View,
    doc: &'a Document,
}

/// A row on screen.
#[derive(Clone, Copy)]
struct OnScreen<'a> {
    block: usize,
    row: usize,
    laid: &'a Laid,
    map: Map,
}

impl<'a> Layout<'a> {
    pub(crate) fn new(view: &'a View, doc: &'a Document) -> Self {
        Self { view, doc }
    }

    /// The stop for a place: the nearest one at or before it for `Before`, and at
    /// or after it for `After`. Hidden syntax at either end of a line goes to
    /// that end.
    ///
    /// # Errors
    ///
    /// [`QueryError`].
    pub fn snap(&self, at: Pos) -> Result<Pos, QueryError> {
        let name = self.view.name(self.spot(at)?);
        Ok(match name.offset == at.offset {
            true => at,
            false => name,
        })
    }

    /// Where a caret at a place is drawn, also if that is not on screen.
    ///
    /// # Errors
    ///
    /// [`QueryError`].
    pub fn caret(&self, at: Pos) -> Result<Caret, QueryError> {
        let Spot { block, stop } = self.spot(at)?;
        let laid = self.known(block)?;
        let line = laid.lines[laid.row_of(stop)];
        let map = self.view.row_map(block, line.top);
        let x = laid.x_of(stop);
        Ok(Caret {
            rect: map.rect(
                x,
                line.baseline - line.ascent,
                0.0,
                line.ascent + line.descent,
            ),
            x,
            exact: if self.view.sheets.is_some() {
                self.view.prefix_exact(block + 1)
            } else {
                let heights = self.view.heights();
                let first = heights.at(self.view.top()).unwrap_or(block);
                let (from, to) = (block.min(first), block.max(first));
                (heights.before(to) - heights.before(from)).is_exact()
            },
        })
    }

    /// Where a caret goes from a place. At the ends of the text it stays.
    ///
    /// # Errors
    ///
    /// [`QueryError`].
    pub fn step(&self, from: Pos, step: Step) -> Result<Pos, QueryError> {
        self.check(from)?;
        let spot = self.view.step(from, step);
        let spot = spot.map_err(|miss| self.error(miss, Question::Step(from, step)))?;
        Ok(self.view.name(spot))
    }

    /// The line on screen that a place is in.
    ///
    /// # Errors
    ///
    /// [`QueryError`].
    pub fn line(&self, at: Pos) -> Result<Line<'a>, QueryError> {
        let Spot { block, stop } = self.spot(at)?;
        let laid = self.known(block)?;
        Ok(self.line_at(OnScreen {
            block,
            row: laid.row_of(stop),
            laid,
            map: self.view.row_map(block, laid.lines[laid.row_of(stop)].top),
        }))
    }

    /// The displayed text around a place, and the way back from it.
    ///
    /// # Errors
    ///
    /// [`QueryError`].
    pub fn passage(&self, at: Pos) -> Result<Passage<'a>, QueryError> {
        let Spot { block, stop } = self.spot(at)?;
        let laid = self.known(block)?;
        let unit = laid.unit_of(stop);
        let Range { start, end } = laid.shown.units[unit].shown;
        Ok(Passage {
            text: &laid.shown.text[start as usize..end as usize],
            at: (stop.at - start) as usize,
            laid,
            unit,
            block: self.view.slots()[block].at as usize,
        })
    }

    /// The object that ends or begins at a place, if there is one: before it, or
    /// after it. A diagram that is shown as its source is text and none, and only
    /// [`Self::hit`] names it.
    ///
    /// # Errors
    ///
    /// [`QueryError`].
    pub fn beside(&self, at: Pos, side: Affinity) -> Result<Option<Object>, QueryError> {
        let Spot { block, stop } = self.spot(at)?;
        let objects = &self.known(block)?.shown.objects;
        let object = objects.get(match side {
            Affinity::Before => objects.partition_point(|o| o.shown.end < stop.at),
            Affinity::After => objects.partition_point(|o| o.shown.start < stop.at),
        });
        let object = object.filter(|object| match side {
            _ if object.thing.is_source() => false,
            Affinity::Before => object.shown.end == stop.at,
            Affinity::After => object.shown.start == stop.at,
        });
        Ok(object.map(|object| self.object(block, object)))
    }

    /// What is at a point, or nearest to it. In a document that shows nothing it
    /// is the start of the text. In the companion it is the place in the source
    /// that is shown there.
    #[must_use]
    pub fn hit(&self, point: Point) -> Hit<'a> {
        if let Some(hit) = self.hit_companion(point) {
            return hit;
        }
        let Some(found) = self.view.hit(point) else {
            return Hit {
                at: Pos {
                    offset: 0,
                    affinity: Affinity::After,
                },
                object: None,
                link: None,
            };
        };
        let Spot { block, .. } = found.spot;
        let at = self.view.name(found.spot);
        let row = self.view.laid(block).map(|laid| OnScreen {
            block,
            row: found.row,
            laid,
            map: self.view.row_map(block, laid.lines[found.row].top),
        });
        let (object, link) = row.map_or((None, None), |row| self.under(row, found.cell, point));
        Hit { at, object, link }
    }

    /// The object in a cell of a row and the link there, if `point` is on them.
    fn under(
        &self,
        row: OnScreen<'a>,
        cell: Option<usize>,
        point: Point,
    ) -> (Option<Object>, Option<Link<'a>>) {
        let is_at = |rect: &Rect| {
            let (x, y) = (point.x() - rect.x, point.y() - rect.y);
            (0.0..rect.width).contains(&x) && (0.0..rect.height).contains(&y)
        };
        let object = cell.and_then(|cell| {
            let cell = row.laid.cells(row.row)[cell];
            let is_here = is_at(&self.rect(row, cell.left, cell.right));
            let objects = &row.laid.shown.objects;
            let object = objects.get(objects.partition_point(|o| o.shown.end <= cell.start));
            let object = object.filter(|o| is_here && o.shown.start <= cell.start);
            object.map(|object| self.object(row.block, object))
        });
        let mut links = Vec::new();
        self.links_of(row, &mut links);
        (object, links.into_iter().find(|link| is_at(&link.rect)))
    }

    /// The same as [`Self::hit`], if the point is in the companion and that shows
    /// something. One of an earlier text is a picture: it has places, and no
    /// objects and links.
    fn hit_companion(&self, point: Point) -> Option<Hit<'a>> {
        let (picture, _) = self.view.companion()?;
        let shot = picture.shot()?;
        let map = self.view.companion_map()?;
        let (x, y) = map.local(point);
        if !(0..shot.laid.height).contains(&y) {
            return None;
        }
        if let Some(s) = &self.view.sheets
            && !(0.0..s.paper.width()).contains(&x)
        {
            return None;
        }
        let row = OnScreen {
            block: picture.place.block,
            row: shot.laid.row_at(x, y),
            laid: &shot.laid,
            map,
        };
        let (stop, cell) = shot.laid.hit(row.row, x);
        let Pos { offset, affinity } = shot.laid.name(stop);
        let at = Pos {
            offset: shot.place.at + offset,
            affinity,
        };
        let is_current = picture.state() == Some(PreviewState::Current);
        let now = match is_current {
            true => Some(at),
            false => self.doc.map(shot.revision, at),
        };
        let at = now.unwrap_or(Pos {
            offset: picture.place.at,
            affinity: Affinity::After,
        });
        let at = self.view.name(self.view.spot(at).ok()?);
        let (object, link) = match is_current {
            true => self.under(row, cell, point),
            false => (None, None),
        };
        Some(Hit { at, object, link })
    }

    /// The preview below the source of what the main selection is inside of: a
    /// display formula, a diagram, or a table that is all source. `None` if there
    /// is none on screen.
    ///
    /// Its links are among [`Self::links`]. No other question leads into it.
    #[must_use]
    pub fn companion(&self) -> Option<Preview> {
        self.view.companion().and_then(preview)
    }

    /// The preview beside the line, of the formula in it that the main selection
    /// is inside of. It covers other text, and [`Self::hit`] looks through it.
    /// `None` if there is none on screen.
    #[must_use]
    pub fn float(&self) -> Option<Preview> {
        self.view.float().and_then(preview)
    }

    /// The lines on screen, in the order of the text: from top to bottom, and in a
    /// table cell by cell.
    pub fn lines(&self) -> impl Iterator<Item = Line<'a>> + use<'a> {
        let layout = *self;
        self.rows()
            .map(move |row| layout.line_at(row))
            .filter(move |line| layout.across(line.rect))
    }

    /// The links on screen, each once for every line that it is on. One inside
    /// of another comes first.
    pub fn links(&self) -> impl Iterator<Item = Link<'a>> + use<'a> {
        let layout = *self;
        let mut own = self.companion_rows().peekable();
        // They come where their source ends.
        let after = self.view.room().map(|(block, room)| (block, room.after));
        let mut rows = self.rows().peekable();
        let rows = std::iter::from_fn(move || {
            let is_before = |row: &OnScreen<'_>| {
                let end = row.laid.sheet.rows[row.row].text.start;
                after.is_none_or(|(block, after)| {
                    let after = || row.laid.shown.place(after, Affinity::Before);
                    row.block < block || row.block == block && end <= after()
                })
            };
            rows.next_if(is_before)
                .or_else(|| own.next())
                .or_else(|| rows.next())
        });
        rows.flat_map(move |row| {
            let mut links = Vec::new();
            layout.links_of(row, &mut links);
            links
                .into_iter()
                .filter(move |link| layout.across(link.rect))
        })
    }

    /// Adds the rectangles of the part of `range` that is on screen to `out`. A
    /// replacement that it touches is in it as a whole.
    ///
    /// # Errors
    ///
    /// [`QueryError::NoSuchPlace`], if one of its ends is none or if it ends
    /// before it begins.
    pub fn rects(&self, range: Range<usize>, out: &mut Vec<Rect>) -> Result<(), QueryError> {
        if self.doc.text().get(range.clone()).is_none() {
            return Err(QueryError::NoSuchPlace);
        }
        let mut last = None;
        for row in self.rows() {
            let shown = match last {
                Some((block, shown)) if block == row.block => shown,
                _ => self.shown(row, &range),
            };
            last = Some((row.block, shown.clone()));
            self.parts(row, &shown, out);
        }
        Ok(())
    }

    /// What is shown as source: whole lines, whole blocks, or cells. In the order
    /// of the text, and two of them do not meet.
    #[must_use]
    pub fn revealed(&self) -> &'a [Range<usize>] {
        self.view.revealed()
    }

    // ---- Within ----

    fn check(&self, at: Pos) -> Result<(), QueryError> {
        match self.doc.text().is_char_boundary(at.offset) {
            true => Ok(()),
            false => Err(QueryError::NoSuchPlace),
        }
    }

    fn error(&self, miss: Miss, question: Question) -> QueryError {
        match (miss, self.view.stamp()) {
            (Miss::Block(_), Some(stamp)) => QueryError::NotLaidOut(Need {
                stamp: stamp.clone(),
                question,
            }),
            _ => QueryError::NoSuchPlace,
        }
    }

    fn spot(&self, at: Pos) -> Result<Spot, QueryError> {
        self.check(at)?;
        let spot = self.view.spot(at);
        spot.map_err(|miss| self.error(miss, Question::Spot(at)))
    }

    /// The layout of a block that a spot was found in.
    fn known(&self, block: usize) -> Result<&'a Laid, QueryError> {
        let laid = self.view.laid(block);
        laid.map(|laid| &**laid).ok_or(QueryError::NoSuchPlace)
    }

    /// Fills both layers for this viewport. The list keeps its storage for the
    /// next frame. Draw the host's selections between them and the caret last.
    pub fn paint(&self, out: &mut crate::DisplayList) {
        if self.view.sheets.is_some() {
            out.paint_sheets(self.view, None);
        } else {
            out.paint(self.view);
        }
    }

    /// A sheet in viewport coordinates. Its breaks can still move when a
    /// height above it or an image size becomes known.
    ///
    /// # Errors
    ///
    /// [`QueryError::NotBroken`] until this sheet is known, or
    /// [`QueryError::NoSuchPlace`] past the end or in scrolling text.
    pub fn page(&self, number: u32) -> Result<Page, QueryError> {
        let s = self.view.sheets.as_ref().ok_or(QueryError::NoSuchPlace)?;
        if number >= s.count() {
            return Err(if s.exact {
                QueryError::NoSuchPlace
            } else {
                QueryError::NotBroken
            });
        }
        if !s.is_broken(number, self.view.heights()) {
            return Err(QueryError::NotBroken);
        }
        Ok(Page {
            number,
            range: s.source(
                number,
                |i| self.view.slots()[i].at as usize,
                self.doc.text().len(),
            ),
            rect: s.rect(number),
            exact: s.exact || self.view.prefix_exact(s.breaks.through(number)),
        })
    }

    /// The sheets visible in the viewport, in reading order.
    pub fn pages(&self) -> impl Iterator<Item = Page> + use<'a> {
        let layout = *self;
        self.view
            .sheets
            .iter()
            .flat_map(|s| s.visible())
            .filter_map(move |n| layout.page(n).ok())
    }

    /// One whole sheet from its upper left, without the viewport or zoom.
    ///
    /// # Errors
    ///
    /// As [`Self::page`], and [`QueryError::NotLaidOut`] if a block on this
    /// page has left the view. An error leaves the display list alone.
    pub fn paint_page(&self, number: u32, out: &mut crate::DisplayList) -> Result<(), QueryError> {
        self.page(number)?;
        let s = self.view.sheets.as_ref().ok_or(QueryError::NoSuchPlace)?;
        if let Some(part) = s
            .parts(number, true)
            .find(|part| self.view.laid(part.block).is_none())
        {
            return Err(self.error(Miss::Block(part.block), Question::Page(number)));
        }
        out.paint_sheets(self.view, Some(number));
        Ok(())
    }

    /// The blocks on screen, also when only their padding is visible.
    fn visible(&self) -> impl Iterator<Item = (usize, Units, &'a Laid)> + use<'a> {
        let view = self.view;
        let below = |y: Units| y < view.screen();
        let first = view.heights().at(view.top());
        let blocks = std::iter::successors(first, |block| view.heights().below(*block));
        let blocks = blocks.map(|block| (block, view.heights().before(block).height - view.top()));
        let blocks = blocks.take_while(move |(_, top)| below(*top));
        blocks.filter_map(move |(block, top)| Some((block, top, view.laid(block)?.as_ref())))
    }

    /// The rows on screen.
    fn rows(&self) -> impl Iterator<Item = OnScreen<'a>> + use<'a> {
        let view = self.view;
        let scrolling = self
            .visible()
            .take(if view.sheets.is_none() { usize::MAX } else { 0 })
            .map(move |(block, top, _)| Part {
                block,
                map: Map::scroll(view.left(), top, view.screen()),
            });
        let pages = view
            .sheets
            .iter()
            .flat_map(|s| s.visible().flat_map(|n| s.parts(n, false)));
        scrolling
            .chain(pages)
            .filter_map(move |Part { block, map }| Some((block, map, view.laid(block)?)))
            .flat_map(move |(block, map, laid)| {
                laid.rows_in(map.in_view(view.screen()))
                    .map(move |row| OnScreen {
                        block,
                        row,
                        laid,
                        map,
                    })
            })
    }

    /// The rows of the companion that are on screen, if it shows this text.
    fn companion_rows(&self) -> impl Iterator<Item = OnScreen<'a>> + use<'a> {
        let view = self.view;
        let shown = view.companion().and_then(|(picture, _)| {
            let is_current = picture.state() == Some(PreviewState::Current);
            let shot = picture.shot().filter(|_| is_current)?;
            Some((picture.place.block, &*shot.laid, view.companion_map()?))
        });
        shown.into_iter().flat_map(move |(block, laid, map)| {
            let rows = laid.rows_in(map.in_view(view.screen()));
            rows.map(move |row| OnScreen {
                block,
                row,
                laid,
                map,
            })
        })
    }

    /// A page may be panned fully beyond its text while its paper still
    /// meets the viewport. Empty lines count at their caret.
    fn across(&self, rect: Rect) -> bool {
        self.view.sheets.as_ref().is_none_or(|s| {
            rect.x < s.viewport.width()
                && (rect.x + rect.width > 0.0 || rect.x == 0.0 && rect.width == 0.0)
        })
    }

    /// The part of a row from `left` to `right` in the text area, as far as it is on
    /// the sheet.
    fn rect(&self, row: OnScreen<'_>, left: f32, right: f32) -> Rect {
        let line = row.laid.lines[row.row];
        row.map.rect(left, line.top, right - left, line.height)
    }

    fn source(&self, block: usize, range: &Range<u32>) -> Range<usize> {
        let at = self.view.slots()[block].at;
        (at + range.start) as usize..(at + range.end) as usize
    }

    fn line_at(&self, row: OnScreen<'a>) -> Line<'a> {
        let OnScreen { block, laid, .. } = row;
        let of = &laid.sheet.rows[row.row];
        let name = |stop| self.view.name(Spot { block, stop }).offset;
        let [start, end] = laid.row_around(row.row).map(name);
        Line {
            range: start..end,
            rect: self.rect(row, of.left, of.right),
            text: &laid.shown.text[of.text.start as usize..of.text.end as usize],
        }
    }

    fn object(&self, block: usize, object: &crate::shown::Object) -> Object {
        Object {
            range: self.source(block, &object.source),
            kind: match object.thing {
                Thing::Formula(_) => ObjectKind::Formula,
                Thing::TaskBox { checked } => ObjectKind::TaskBox { checked },
                Thing::Footnote => ObjectKind::Footnote,
                Thing::Image(ref seen) => ObjectKind::Image(seen.id),
                Thing::Diagram(ref seen) => ObjectKind::Diagram(seen.id),
            },
        }
    }

    /// What `range` of the text displays in the block of a row.
    fn shown(&self, row: OnScreen<'_>, range: &Range<usize>) -> Range<u32> {
        let at = self.view.slots()[row.block].at as usize;
        let shown = &row.laid.shown;
        let within = |offset: usize| offset.saturating_sub(at).min(shown.len as usize) as u32;
        shown.cover(within(range.start)..within(range.end))
    }

    /// The rectangles of the cells of a row that begin in `shown`, from left to
    /// right. Neighbours are one.
    fn parts(&self, row: OnScreen<'_>, shown: &Range<u32>, out: &mut Vec<Rect>) {
        let mut parts = Vec::new();
        row.laid.spans(row.row, shown, &mut parts);
        let rects = parts
            .iter()
            .map(|(left, right)| self.rect(row, *left, *right));
        out.extend(rects.filter(|r| self.across(*r)));
    }

    /// The links of a row, inner ones first.
    fn links_of(&self, row: OnScreen<'a>, out: &mut Vec<Link<'a>>) {
        let OnScreen { block, laid, .. } = row;
        let sets = &laid.sets;
        let from = sets.partition_point(|set| (set.row as usize) < row.row);
        let sets = sets[from..].iter();
        for set in sets.take_while(|set| set.row as usize == row.row) {
            let object = &laid.shown.objects[set.object as usize];
            let Thing::Formula(formula) = &object.thing else {
                continue;
            };
            let baseline = row.map.at(laid.lines[row.row].baseline);
            let links = formula.links.iter().map(|link| {
                let [x, y] = laid.places[(set.places.start + link.piece) as usize];
                let [left, top, right, bottom] = link.place;
                let [left, right] = [left, right].map(|at| set.x + (x + at) * set.size);
                let [top, bottom] = [top, bottom].map(|at| (y + at) * set.size);
                Link {
                    range: self.source(block, &object.source),
                    class: link.class,
                    target: &link.target,
                    rect: row.map.cut(Rect {
                        x: row.map.left(left),
                        y: baseline + top * row.map.scale,
                        width: (right - left) * row.map.scale,
                        height: (bottom - top) * row.map.scale,
                    }),
                }
            });
            // One that is beside the sheet has nothing left.
            out.extend(links.filter(|link| link.rect.width > 0.0 && link.rect.height > 0.0));
        }
        let text = &laid.sheet.rows[row.row].text;
        let body = &self.doc.blocks()[block].body;
        let links = &laid.shown.links;
        let from = links.partition_point(|link| link.shown.end <= text.start);
        let to = links.partition_point(|link| link.shown.start < text.end);
        for link in &links[from..to] {
            let target = body.get(link.url);
            let mut rects = Vec::new();
            self.parts(row, &link.shown, &mut rects);
            out.extend(rects.into_iter().map(|rect| Link {
                range: self.source(block, &link.source),
                class: TargetClass::of(target),
                target,
                rect,
            }));
        }
        // In the order of the text, and an inner one before the one around it.
        out.sort_by_key(|link| link.range.end);
    }
}
