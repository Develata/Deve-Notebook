//! How one pane shows one document.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::Arc,
};

use crate::{
    block::{Area, Laid, Units, lay_out, length, units},
    changes::{Affinity, Pos},
    document::{Block, BlockId, Document, DocumentId, TextRevision},
    geometry::{Delta, Point, Size},
    heights::{Heights, Stretch},
    math::Definitions,
    numbers::{List, Numbers, Table, Used},
    query::{Layout, Need, Spot},
    resources::Resources,
    settings::{Mode, Settings},
    source::model::What,
};

/// How many formulas an update reads for their numbers, beside those that it
/// draws.
const READ_AHEAD: usize = 64;

/// Tells one view from every other one.
// The address of an allocation that every copy keeps alive.
#[derive(Clone, Debug)]
struct ViewId(Arc<()>);

impl PartialEq for ViewId {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for ViewId {}

/// Names what a view shows. An answer is good for the stamp it was given under,
/// and under one stamp it never changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamp {
    document: DocumentId,
    revision: TextRevision,
    view: ViewId,
    generation: u64,
}

impl Stamp {
    /// The document that is shown.
    #[must_use]
    pub fn document(&self) -> &DocumentId {
        &self.document
    }

    /// The revision of its text.
    #[must_use]
    pub fn revision(&self) -> TextRevision {
        self.revision
    }

    /// Counts the updates of the view that changed something.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.generation
    }
}

/// Why a stamp, a revision or a document is not the one that is needed. The
/// first difference in this order is named.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Stale {
    /// It belongs to another document. Nothing of it can be used here.
    #[error("this belongs to another document")]
    Document,
    /// It belongs to another view. Its offsets can be used here.
    #[error("this belongs to another view")]
    View,
    /// The view shows nothing: it had no update yet, or none since
    /// [`View::follow`].
    #[error("the view has no layout")]
    NoLayout,
    /// The text is another one. Offsets go through [`Document::map`].
    #[error("the document is at revision {have:?}")]
    Revision {
        /// The one of the document.
        have: TextRevision,
    },
    /// The layout is another one. Offsets are still good.
    #[error("the view is at generation {have}")]
    Generation {
        /// The one of the view.
        have: u64,
    },
}

/// Why a view was not updated. It is as it was before.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum UpdateError {
    /// The input is not about this document at its revision.
    #[error(transparent)]
    Stale(#[from] Stale),
    /// An offset of the input lies outside of the text, or inside of a
    /// character.
    #[error("no place in the text has the offset {offset}")]
    Offset {
        /// The first one that was found.
        offset: usize,
    },
}

/// A selection, or a caret if both ends are the same place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    /// Where it began.
    pub anchor: Pos,
    /// Where it ends, and where the caret is.
    pub head: Pos,
}

/// Where a line is brought to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    /// To the upper edge.
    Start,
    /// To the middle.
    Center,
    /// To the lower edge.
    End,
    /// Nowhere, if all of it is on screen, else to the nearer edge.
    Nearest,
}

/// A movement of the viewport.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Scroll {
    /// None. The line that stays does so.
    #[default]
    Keep,
    /// By a distance in the text: down and to the right if it is positive.
    By(Delta),
    /// To the line of a place.
    To {
        /// The place.
        at: Pos,
        /// Where its line goes.
        align: Align,
    },
    /// What is under this point stays there, for a zoom.
    Around(Point),
}

/// All that a view depends on beside the document and the resources.
#[derive(Clone, Copy, Debug)]
pub struct Input<'a> {
    /// The text that the offsets below are of.
    pub revision: TextRevision,
    /// Compared with those of the last update.
    pub settings: &'a Settings,
    /// Its size in logical units.
    pub viewport: Size,
    /// Applied once.
    pub scroll: Scroll,
    /// The first one is the main one.
    pub selections: &'a [Selection],
}

/// Whether the view could follow the edits of the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    /// The line that stays is the same one.
    Kept,
    /// There were too many edits since the last update. The line that has the
    /// old offset now stays.
    Reset,
}

/// Where the viewport is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollState {
    /// The size of all that can be scrolled to.
    pub content: Size,
    /// The upper left corner of the viewport in it.
    pub offset: Point,
    /// Whether no height is an estimate any more, and every equation number is in
    /// its place.
    pub exact: bool,
}

/// What an update led to.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    /// The name of what is shown now.
    pub stamp: Stamp,
    /// Whether the view could follow the text.
    pub anchor: Anchor,
    /// Where the viewport is.
    pub scroll: ScrollState,
    /// How many blocks have a height that is an estimate.
    pub remaining: usize,
    /// How many formulas are not read yet for their equation numbers. While there
    /// are any, some numbers and references are empty.
    pub unread: usize,
}

/// What [`View::advance`] has left. If that is nothing, the next update of the same
/// text in the same settings and width is exact.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    /// How many blocks have a height that is an estimate, as far as it is known.
    /// It can grow when the last formula is read.
    pub remaining: usize,
    /// How many formulas are not read yet for their equation numbers.
    pub unread: usize,
}

/// A block of the text that is shown, in the same place of the list as in the
/// document.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Slot {
    pub id: BlockId,
    /// Where it starts in the text.
    pub at: u32,
}

/// A line that keeps its place on the screen.
#[derive(Clone, Copy, Debug)]
struct Stay {
    at: Pos,
    hold: Hold,
}

/// Where on the screen the line of a place goes.
#[derive(Clone, Copy, Debug)]
enum Hold {
    /// Its upper edge.
    Top(Units),
    /// The point that has this part of its height above it.
    Part {
        y: Units,
        part: f32,
    },
    Align(Align),
}

impl Hold {
    /// The upper edge of a line of `height` in a viewport of `screen`.
    fn top(self, height: Units, screen: Units) -> Units {
        match self {
            Self::Top(top) => top,
            Self::Part { y, part } => y - (height as f32 * part) as Units,
            Self::Align(Align::Start | Align::Nearest) => 0,
            Self::Align(Align::Center) => (screen - height) / 2,
            Self::Align(Align::End) => screen - height,
        }
    }
}

/// What was found out since the last update. The next one takes it.
///
/// **Invariants:** `heights` are right for the newest table. `doubts` are the
/// blocks with a known height that is not, and that have none in `heights`.
#[derive(Debug, Default)]
struct Aside {
    /// By [`View::prepare`], for the table of the view.
    laid: HashMap<usize, Arc<Laid>>,
    heights: HashMap<usize, (Units, Arc<[Used]>)>,
    /// How many of these are estimates in the view.
    known: usize,
    /// Every estimate before this block is in `heights`.
    next: usize,
    /// The one that the next update will have, if everything was read since the
    /// last one.
    table: Option<Table>,
    doubts: BTreeSet<usize>,
}

/// How one pane shows one document.
///
/// It belongs to one document for life. It keeps the layout of what is on screen
/// and about one screen on either side, and a height for every block.
///
/// **Invariants:**
/// - `slots`, `used` and `heights` have the same length. `slots` are the blocks of
///   the text at `listed`, and `list` has the formulas of the same text.
/// - A layout in `laid`, and a height that is known, are what `table` leads to.
pub struct View {
    document: DocumentId,
    id: ViewId,
    generation: u64,
    stamp: Option<Stamp>,
    /// The text of the last update or [`View::follow`].
    revision: TextRevision,
    settings: Option<(Settings, Definitions)>,
    viewport: Size,
    /// The text area: its left edge in the viewport, and its width.
    area: (f32, f32),
    slots: Vec<Slot>,
    listed: Option<TextRevision>,
    heights: Heights,
    /// What the height of a block was found with, if it is known.
    used: Vec<Arc<[Used]>>,
    list: List,
    table: Table,
    laid: HashMap<BlockId, Arc<Laid>>,
    /// The blocks that the last frame needs.
    near: HashSet<BlockId>,
    /// Of the viewport in the content.
    top: Units,
    /// The caret of the last update.
    head: Option<Pos>,
    /// What stays, in a view without a layout.
    rest: Stay,
    aside: Aside,
    /// Whether an answer may be another one than before this update.
    is_news: bool,
    /// [`READ_AHEAD`], and less in tests.
    pub(crate) ahead: usize,
    /// Blocks that were laid out since the view was made.
    work: u64,
}

const START: Stay = Stay {
    at: Pos {
        offset: 0,
        affinity: Affinity::After,
    },
    hold: Hold::Top(0),
};

impl View {
    /// A view of `doc`. It shows nothing before its first update.
    #[must_use]
    pub fn new(doc: &Document) -> Self {
        Self {
            document: doc.id().clone(),
            id: ViewId(Arc::new(())),
            generation: 0,
            stamp: None,
            revision: doc.revision(),
            settings: None,
            viewport: Size::default(),
            area: (0.0, 0.0),
            slots: Vec::new(),
            listed: None,
            heights: Heights::default(),
            used: Vec::new(),
            list: List::default(),
            table: Table::default(),
            laid: HashMap::new(),
            near: HashSet::new(),
            top: 0,
            head: None,
            rest: START,
            aside: Aside::default(),
            is_news: false,
            ahead: READ_AHEAD,
            work: 0,
        }
    }

    /// The name of what is shown. `None` before the first update, and after
    /// [`View::follow`].
    #[must_use]
    pub fn stamp(&self) -> Option<&Stamp> {
        self.stamp.as_ref()
    }

    /// Brings the view to `doc` and `input`: once for each frame.
    ///
    /// It lays out what is on screen and about one screen on either side, and
    /// each block whole, and reads up to 64 more formulas for their numbers.
    /// Beside that it takes O(log blocks), and O(blocks) if the text, the
    /// settings, the width or an equation number changed.
    ///
    /// # Errors
    ///
    /// [`UpdateError`]. Nothing has changed then.
    pub fn update(
        &mut self,
        doc: &Document,
        res: &mut Resources,
        input: &Input<'_>,
    ) -> Result<Report, UpdateError> {
        if *doc.id() != self.document {
            return Err(Stale::Document.into());
        }
        let have = doc.revision();
        if input.revision != have {
            return Err(Stale::Revision { have }.into());
        }
        let ends = input.selections.iter().flat_map(|s| [s.anchor, s.head]);
        let to = match input.scroll {
            Scroll::To { at, .. } => Some(at),
            _ => None,
        };
        let wrong = |at: &Pos| !doc.text().is_char_boundary(at.offset);
        if let Some(Pos { offset, .. }) = ends.chain(to).find(wrong) {
            return Err(UpdateError::Offset { offset });
        }

        let (mut stay, anchor) = self.stay(doc, input);
        self.is_news = self.stamp.is_none() || self.revision != have;
        self.take_aside();
        res.fonts.trim();
        self.settle(doc, res, input);
        self.count(doc, res);
        if let Scroll::By(delta) = input.scroll
            && let Hold::Top(top) = &mut stay.hold
        {
            *top -= units(delta.y());
        }
        let old = self.top;
        if let Scroll::To { at, align } = input.scroll {
            let mut hold = Hold::Align(align);
            if align == Align::Nearest {
                let (block, top, height) = self.line_of(doc, res, at);
                self.place(doc, res, stay);
                let top = self.heights.before(block).height + top - self.top;
                let below = top + height - self.screen();
                hold = match (top < 0, below > 0) {
                    (true, _) => Hold::Align(Align::Start),
                    (false, true) => Hold::Align(Align::End),
                    (false, false) => Hold::Top(top),
                };
            }
            stay = Stay { at, hold };
        }
        self.place(doc, res, stay);
        self.is_news |= self.top != old;
        self.drop_far();

        self.revision = have;
        self.head = input.selections.first().map(|s| s.head);
        self.generation += u64::from(self.is_news);
        let stamp = Stamp {
            document: self.document.clone(),
            revision: have,
            view: self.id.clone(),
            generation: self.generation,
        };
        self.stamp = Some(stamp.clone());
        let (total, unread) = (self.heights.total(), self.unread());
        Ok(Report {
            stamp,
            anchor,
            scroll: ScrollState {
                content: Size::of(self.viewport.width(), length(total.height)),
                offset: Point::new(0.0, length(self.top)).unwrap_or_default(),
                exact: total.guesses == 0 && unread == 0,
            },
            remaining: total.guesses as usize,
            unread,
        })
    }

    /// Brings the line that stays to the text of `doc` and drops the layout, for
    /// a pane that is hidden. It takes O(replacements since the last call), and
    /// a view that does it now and then can follow any number of edits.
    ///
    /// # Errors
    ///
    /// [`Stale::Document`].
    pub fn follow(&mut self, doc: &Document) -> Result<Anchor, Stale> {
        if *doc.id() != self.document {
            return Err(Stale::Document);
        }
        let old = self.standing(self.head);
        let (at, anchor) = self.bring(doc, old.at);
        self.rest = Stay { at, ..old };
        self.head = self.head.map(|head| self.bring(doc, head).0);
        self.revision = doc.revision();
        self.stamp = None;
        self.laid = HashMap::new();
        self.aside = Aside::default();
        Ok(anchor)
    }

    /// Lays out what the question of `need` is about, so that it has an answer.
    /// No answer that was given before changes.
    ///
    /// # Errors
    ///
    /// [`Stale`], if the question was asked under another stamp.
    pub fn prepare(
        &mut self,
        doc: &Document,
        res: &mut Resources,
        need: &Need,
    ) -> Result<(), Stale> {
        self.check(doc, need.stamp())?;
        res.fonts.trim();
        while let Some(block) = need.missing(self) {
            let laid = self.lay_out(doc, res, block, false);
            self.set_aside(block, &laid);
            self.aside.laid.insert(block, Arc::new(laid));
        }
        Ok(())
    }

    /// Reads what is left of the formulas that can have a number, and then finds
    /// the heights of more blocks, from the top: up to `blocks` formulas and
    /// blocks together. What it finds enters with the next update, and no answer
    /// changes before.
    ///
    /// # Errors
    ///
    /// [`Stale`], if the view does not show the text of `doc`.
    pub fn advance(
        &mut self,
        doc: &Document,
        res: &mut Resources,
        blocks: usize,
    ) -> Result<Progress, Stale> {
        let stamp = self.stamp.clone();
        if *doc.id() != self.document {
            return Err(Stale::Document);
        }
        self.check(doc, &stamp.ok_or(Stale::NoLayout)?)?;
        res.fonts.trim();
        let mut left = blocks;
        while left > 0 && self.read(doc, res) {
            left -= 1;
        }
        let unread = self.unread();
        if unread == 0 {
            self.look_ahead();
            for _ in 0..left {
                let Some(block) = self.next_guess() else {
                    break;
                };
                let laid = self.lay_out(doc, res, block, true);
                self.set_aside(block, &laid);
            }
        }
        let guesses = self.heights.total().guesses as usize - self.aside.known;
        Ok(Progress {
            remaining: guesses + self.aside.doubts.len(),
            unread,
        })
    }

    /// The layout under `stamp`, to ask it questions.
    ///
    /// # Errors
    ///
    /// [`Stale`], if `doc` or the view is not at that stamp any more.
    pub fn layout<'a>(&'a self, doc: &'a Document, stamp: &Stamp) -> Result<Layout<'a>, Stale> {
        self.check(doc, stamp)?;
        Ok(Layout::new(self, doc))
    }

    fn check(&self, doc: &Document, stamp: &Stamp) -> Result<(), Stale> {
        if *doc.id() != self.document || stamp.document != self.document {
            return Err(Stale::Document);
        }
        if stamp.view != self.id {
            return Err(Stale::View);
        }
        let Some(have) = &self.stamp else {
            return Err(Stale::NoLayout);
        };
        let revision = doc.revision();
        if stamp.revision != revision || have.revision != revision {
            return Err(Stale::Revision { have: revision });
        }
        match stamp.generation == have.generation {
            true => Ok(()),
            false => Err(Stale::Generation {
                have: have.generation,
            }),
        }
    }

    // ---- What the queries read ----

    pub(crate) fn slots(&self) -> &[Slot] {
        &self.slots
    }

    pub(crate) fn heights(&self) -> &Heights {
        &self.heights
    }

    /// The upper edge of the viewport in the content.
    pub(crate) fn top(&self) -> Units {
        self.top
    }

    /// The height of the viewport.
    pub(crate) fn screen(&self) -> Units {
        units(self.viewport.height())
    }

    /// The left edge of the text area in the viewport.
    pub(crate) fn left(&self) -> f32 {
        self.area.0
    }

    /// The layout of a block, if there is one.
    pub(crate) fn laid(&self, block: usize) -> Option<&Arc<Laid>> {
        let laid = self.laid.get(&self.slots[block].id);
        laid.or_else(|| self.aside.laid.get(&block))
    }

    #[cfg(test)]
    pub(crate) fn work(&self) -> u64 {
        self.work
    }

    /// What the height of a block was found with.
    #[cfg(test)]
    pub(crate) fn used(&self, block: usize) -> &[Used] {
        &self.used[block]
    }

    /// What the invariants of the view and of [`Aside`] say about numbers.
    #[cfg(test)]
    pub(crate) fn assert_sound(&self) {
        let (mut known, mut doubts) = (0, BTreeSet::new());
        for block in 0..self.slots.len() {
            let used = &self.used[block];
            let is_guess = self.heights.get(block).guesses > 0;
            assert!(!is_guess || used.is_empty(), "{block}");
            assert!(self.agrees(&self.table, block, used), "{block}");
            if let Some(laid) = self.laid(block) {
                assert!(self.agrees(&self.table, block, &laid.used), "{block}");
            }
            if let Some((_, used)) = self.aside.heights.get(&block) {
                assert!(self.agrees(self.newest(), block, used), "{block}");
                known += usize::from(is_guess);
            } else if !self.agrees(self.newest(), block, used) {
                doubts.insert(block);
            }
        }
        assert_eq!((known, &doubts), (self.aside.known, &self.aside.doubts));
    }

    /// The blocks that are laid out, for tests.
    #[cfg(test)]
    pub(crate) fn held(&self) -> usize {
        self.laid.len()
    }

    /// A new view of the same place.
    #[cfg(test)]
    pub(crate) fn again(&self, doc: &Document) -> Self {
        Self {
            rest: self.first_line(),
            ..Self::new(doc)
        }
    }

    // ---- The steps of an update ----

    /// The line that stays, in the text of the last update, for a caret at
    /// `head` in the same text: its line if it was on screen, else the first
    /// one that is.
    fn standing(&self, head: Option<Pos>) -> Stay {
        if self.stamp.is_none() {
            return self.rest;
        }
        if let Some(line) = head.and_then(|head| self.on_screen(head)) {
            return line;
        }
        self.first_line()
    }

    /// What stays in the text of `doc`.
    fn stay(&self, doc: &Document, input: &Input<'_>) -> (Stay, Anchor) {
        let is_same = doc.revision() == self.revision;
        let old = match input.scroll {
            Scroll::Around(point) if self.stamp.is_some() => self.under(point),
            _ if is_same => self.standing(input.selections.first().map(|s| s.head)),
            _ => self.standing(self.head),
        };
        let (at, anchor) = self.bring(doc, old.at);
        (Stay { at, ..old }, anchor)
    }

    /// Where a place of the last update is in the text of `doc`.
    fn bring(&self, doc: &Document, at: Pos) -> (Pos, Anchor) {
        // A view that showed nothing yet begins at the start of any text.
        if doc.revision() == self.revision || self.listed.is_none() {
            return (at, Anchor::Kept);
        }
        let after = Pos {
            affinity: Affinity::After,
            ..at
        };
        match doc.map(self.revision, after) {
            Some(now) => (
                Pos {
                    offset: now.offset,
                    ..at
                },
                Anchor::Kept,
            ),
            None => {
                let offset = doc.text().floor_char_boundary(at.offset);
                (Pos { offset, ..at }, Anchor::Reset)
            }
        }
    }

    fn take_aside(&mut self) {
        let aside = std::mem::take(&mut self.aside);
        self.is_news |= !aside.laid.is_empty();
        for (block, (height, used)) in aside.heights {
            self.is_news |= self.heights.set(block, height);
            self.used[block] = used;
        }
        for (block, laid) in aside.laid {
            self.laid.insert(self.slots[block].id, laid);
        }
    }

    /// Takes the settings, the width and the blocks.
    fn settle(&mut self, doc: &Document, res: &mut Resources, input: &Input<'_>) {
        let metrics = &input.settings.metrics;
        let wide = input.viewport.width();
        let room = (wide - 2.0 * metrics.margin.get()).max(0.0);
        let width = room.min(metrics.column.get());
        let area = ((wide - width) / 2.0, width);
        let has_same = |old: &(Settings, Definitions)| old.0 == *input.settings;
        let is_set = self.settings.as_ref().is_some_and(has_same);
        let mut says_other = false;
        if !is_set {
            let definitions = res.math.definitions(&input.settings.macros);
            let is_same = |old: &(Settings, Definitions)| old.1.is(&definitions);
            says_other = !self.settings.as_ref().is_some_and(is_same);
            self.settings = Some((input.settings.clone(), definitions));
        }
        let is_other = !is_set || self.area.1 != area.1;
        self.is_news |= is_other || self.area != area || self.viewport != input.viewport;
        (self.area, self.viewport) = (area, input.viewport);
        if is_other {
            self.laid.clear();
        }
        if is_other || self.listed != Some(doc.revision()) {
            self.list(doc, is_other, says_other);
        }
    }

    /// Takes the blocks of `doc`. Those that were there before keep their
    /// height, if `anew` does not say otherwise, and what their formulas say, if
    /// the macros are the same. O(blocks).
    fn list(&mut self, doc: &Document, anew: bool, says_other: bool) {
        let old = std::mem::take(&mut self.slots);
        let new = doc.blocks();
        let mut own: Vec<Stretch> = Vec::with_capacity(new.len());
        // Most are the same from both ends.
        let start = old
            .iter()
            .zip(new)
            .take_while(|(a, b)| a.id == b.id)
            .count();
        let rest = old[start..].iter().rev().zip(new[start..].iter().rev());
        let end = rest.take_while(|(a, b)| a.id == b.id).count();
        let between = old[start..old.len() - end].iter().enumerate();
        let between: HashMap<BlockId, usize> =
            between.map(|(i, slot)| (slot.id, start + i)).collect();
        let area = self.settings.as_ref().map(|(settings, definitions)| Area {
            settings,
            definitions,
            width: self.area.1,
        });
        let area = area.expect("taken before the blocks");
        let before = |(i, block): (usize, &Block)| {
            if i < start {
                Some(i)
            } else if new.len() - i <= end {
                Some(old.len() - (new.len() - i))
            } else {
                between.get(&block.id).copied()
            }
        };
        let mut used = Vec::with_capacity(new.len());
        for (i, block) in new.iter().enumerate() {
            match before((i, block)).filter(|_| !anew) {
                Some(before) => {
                    own.push(self.heights.get(before));
                    used.push(std::mem::take(&mut self.used[before]));
                }
                None => {
                    own.push(area.guess(doc.source(block), &block.body).into());
                    used.push(Arc::default());
                }
            }
        }
        let blocks = new.iter().enumerate().map(|(i, block)| {
            let before = before((i, block)).filter(|_| !says_other);
            (before, &*block.body)
        });
        self.list = List::new(&self.list, area.definitions, blocks);
        self.used = used;
        self.heights = Heights::new(own);
        let slots = new.iter().map(|b| Slot { id: b.id, at: b.at });
        self.slots = slots.collect();
        self.listed = Some(doc.revision());
    }

    /// How many formulas have to be read before every number is known. `Source`
    /// shows none.
    fn unread(&self) -> usize {
        match self.is_source() {
            true => 0,
            false => self.list.unread(),
        }
    }

    fn is_source(&self) -> bool {
        let mode = self.settings.as_ref().map(|(settings, _)| settings.mode);
        mode == Some(Mode::Source)
    }

    /// Reads the next formula that can have a number. Whether there was one.
    fn read(&mut self, doc: &Document, res: &mut Resources) -> bool {
        if self.is_source() {
            return false;
        }
        let Some((block, at)) = self.list.next() else {
            return false;
        };
        let body = &doc.blocks()[block].body;
        let span = body.spans.binary_search_by_key(&at, |span| span.start);
        let Ok(What::Math { tex, .. }) = span.map(|i| body.spans[i].what) else {
            unreachable!("the list has formulas of this text");
        };
        let (_, definitions) = self.settings.as_ref().expect("the view was updated");
        let census = res.math.census(definitions, body.get(tex), true);
        self.list.read(census.unwrap_or_default());
        true
    }

    /// Reads some of the formulas that are not read yet, and makes the table if it
    /// can be another one. A block that reads otherwise then loses its layout, and
    /// its height becomes an estimate. O(blocks + entries), if there is news.
    fn count(&mut self, doc: &Document, res: &mut Resources) {
        for _ in 0..self.ahead {
            if !self.read(doc, res) {
                break;
            }
        }
        if self.is_source() || !self.list.is_new() {
            return;
        }
        self.table = self.list.table();
        self.list.seen();
        // Also if no block reads otherwise: the report can say more.
        self.is_news = true;
        for block in 0..self.slots.len() {
            if !self.agrees(&self.table, block, &self.used[block]) {
                self.used[block] = Arc::default();
                self.heights.doubt(block);
            }
            let id = self.slots[block].id;
            let laid = self.laid.get(&id);
            if laid.is_some_and(|laid| !self.agrees(&self.table, block, &laid.used)) {
                self.laid.remove(&id);
            }
        }
    }

    /// Whether a block that was drawn with `used` is the same with `table`.
    fn agrees(&self, table: &Table, block: usize, used: &[Used]) -> bool {
        let list = &self.list;
        used.is_empty() || Numbers { list, table, block }.agree(used)
    }

    /// The table that the next update will have, as far as that is known.
    fn newest(&self) -> &Table {
        self.aside.table.as_ref().unwrap_or(&self.table)
    }

    /// Makes the table of the next update, once every formula is read, and finds
    /// the heights that are wrong then.
    fn look_ahead(&mut self) {
        if self.is_source() || !self.list.is_new() || self.aside.table.is_some() {
            return;
        }
        let table = self.list.table();
        let mut aside = std::mem::take(&mut self.aside);
        let heights = &mut aside.heights;
        heights.retain(|block, (_, used)| self.agrees(&table, *block, used));
        let is_guess = |block: &usize| self.heights.get(*block).guesses > 0;
        aside.known = heights.keys().filter(|block| is_guess(block)).count();
        debug_assert_eq!(aside.next, 0, "no estimate was looked for before");
        let blocks = 0..self.slots.len();
        let wrong = blocks.filter(|block| !self.agrees(&table, *block, &self.used[*block]));
        aside.doubts = wrong.filter(|block| !heights.contains_key(block)).collect();
        aside.table = Some(table);
        self.aside = aside;
    }

    /// `is_ahead` says that it is for the next update, and not for the stamp.
    fn lay_out(
        &mut self,
        doc: &Document,
        res: &mut Resources,
        block: usize,
        is_ahead: bool,
    ) -> Laid {
        self.work += 1;
        let numbers = Numbers {
            list: &self.list,
            table: match is_ahead {
                true => self.newest(),
                false => &self.table,
            },
            block,
        };
        let (settings, definitions) = self.settings.as_ref().expect("the view was updated");
        let area = Area {
            settings,
            definitions,
            width: self.area.1,
        };
        let block = &doc.blocks()[block];
        let source = doc.source(block);
        let body = &block.body;
        lay_out(&mut res.fonts, &mut res.math, &area, &numbers, source, body)
    }

    /// The layout of a block, which is made if there is none.
    fn lay(&mut self, doc: &Document, res: &mut Resources, block: usize) -> Arc<Laid> {
        let id = self.slots[block].id;
        let laid = match self.laid.get(&id) {
            Some(laid) => Arc::clone(laid),
            None => {
                let laid = Arc::new(self.lay_out(doc, res, block, false));
                self.laid.insert(id, Arc::clone(&laid));
                self.is_news = true;
                laid
            }
        };
        // One that was prepared can be here without its height.
        if self.heights.get(block).guesses > 0 {
            self.is_news |= self.heights.set(block, laid.height);
            self.used[block] = Arc::clone(&laid.used);
        }
        laid
    }

    /// The block of a place, and in it the upper edge and the height of the line
    /// there. A block without lines counts as one. One without height shows
    /// nothing, and is not laid out.
    fn line_of(&mut self, doc: &Document, res: &mut Resources, at: Pos) -> (usize, Units, Units) {
        let block = self.block_at(at.offset);
        if self.heights.get(block).height == 0 {
            return (block, 0, 0);
        }
        let laid = self.lay(doc, res, block);
        if laid.lines.is_empty() {
            return (block, 0, laid.height);
        }
        let offset = at.offset - self.slots[block].at as usize;
        let line = laid.lines[laid.row_of(laid.stop(Pos { offset, ..at }))];
        (block, line.top, line.height)
    }

    /// Lays out the screen so that `stay` holds, or as nearly as the ends of the
    /// text allow.
    fn place(&mut self, doc: &Document, res: &mut Resources, stay: Stay) {
        let (mut block, top, height) = self.line_of(doc, res, stay.at);
        let screen = self.screen();
        let mut y = stay.hold.top(height, screen) - top;
        let beyond = self.beyond();
        if y >= 2 * beyond || y + self.heights.get(block).height <= -beyond {
            // It moves far away, and what lies between is not laid out. The index
            // says what comes on screen.
            let total = self.heights.total().height;
            let top = self.heights.before(block).height - y;
            let top = top.clamp(0, (total - screen).max(0));
            block = self.heights.at(top.min(total - 1)).unwrap_or(block);
            y = self.heights.before(block).height - top;
        }
        self.fill(doc, res, block, y);
        self.top = self.heights.before(block).height - y;
        if self.top < 0 {
            self.fill(doc, res, 0, 0);
            self.top = 0;
        } else if self.top > self.heights.total().height - screen {
            let last = self.heights.total().height - 1;
            if let Some(last) = self.heights.at(last) {
                let height = self.lay(doc, res, last).height;
                self.fill(doc, res, last, screen - height);
            }
            self.top = (self.heights.total().height - screen).max(0);
        }
    }

    /// How far beyond the viewport blocks are laid out: one screen.
    fn beyond(&self) -> Units {
        self.screen().max(1)
    }

    /// Lays out the blocks from one screen above the viewport to one below it, if
    /// the upper edge of `block` is at `y` on the screen. These are now `near`.
    /// If none of them has a line, it goes on to the next one that has, so that
    /// every point has a nearest line.
    ///
    /// **Pre:** `y` is less than one screen below the viewport.
    ///
    /// **Post:** `near` depends on what is where on the screen, and not on the
    /// block that it began with.
    fn fill(&mut self, doc: &Document, res: &mut Resources, block: usize, y: Units) {
        let beyond = self.beyond();
        self.near.clear();
        let (mut first, mut last) = (block, block);
        let mut has_line = false;
        let (mut next, mut bottom) = (Some(block), y);
        while bottom < 2 * beyond
            && let Some(block) = next
        {
            let (height, lines) = self.take(doc, res, block);
            bottom += height;
            last = block;
            next = self.heights.below(block);
            if bottom > -beyond {
                has_line |= lines;
            } else {
                // Its estimate was too high.
                self.near.remove(&self.slots[block].id);
                first = next.unwrap_or(block);
            }
        }
        let mut top = y;
        while top > -beyond
            && let Some(block) = self.heights.above(first)
        {
            let (height, lines) = self.take(doc, res, block);
            top -= height;
            has_line |= lines;
            first = block;
        }
        while !has_line && let Some(block) = self.heights.below(last) {
            (last, has_line) = (block, self.take(doc, res, block).1);
        }
        while !has_line && let Some(block) = self.heights.above(first) {
            (first, has_line) = (block, self.take(doc, res, block).1);
        }
    }

    /// Lays out a block that is near. The answer is its height, and whether it
    /// has a line.
    fn take(&mut self, doc: &Document, res: &mut Resources, block: usize) -> (Units, bool) {
        if self.heights.get(block).height == 0 {
            return (0, false);
        }
        self.near.insert(self.slots[block].id);
        let laid = self.lay(doc, res, block);
        (laid.height, !laid.lines.is_empty())
    }

    /// Drops the layouts that the last [`Self::fill`] did not need.
    fn drop_far(&mut self) {
        let before = self.laid.len();
        self.laid.retain(|id, _| self.near.contains(id));
        self.is_news |= self.laid.len() < before;
    }

    /// Takes a height for the next update, if it is right then.
    fn set_aside(&mut self, block: usize, laid: &Laid) {
        if !self.agrees(self.newest(), block, &laid.used) {
            return;
        }
        let own = (laid.height, Arc::clone(&laid.used));
        let is_new = self.aside.heights.insert(block, own).is_none();
        let is_guess = self.heights.get(block).guesses > 0;
        self.aside.known += usize::from(is_new && is_guess);
        self.aside.doubts.remove(&block);
    }

    /// The next block whose height is not known.
    fn next_guess(&mut self) -> Option<usize> {
        loop {
            let before = self.heights.before(self.aside.next).guesses;
            let Some(block) = self.heights.guess(before) else {
                return self.aside.doubts.first().copied();
            };
            self.aside.next = block + 1;
            if !self.aside.heights.contains_key(&block) {
                return Some(block);
            }
        }
    }

    /// The block that has the character behind `offset`, or the last one.
    pub(crate) fn block_at(&self, offset: usize) -> usize {
        let next = self.slots.partition_point(|s| s.at as usize <= offset);
        next.saturating_sub(1)
    }

    /// The line of a place, if a part of it is on screen.
    fn on_screen(&self, at: Pos) -> Option<Stay> {
        let spot = self.spot(at).ok()?;
        let laid = self.laid(spot.block)?;
        let line = laid.lines[laid.row_of(spot.stop)];
        let top = self.heights.before(spot.block).height + line.top - self.top;
        let is_on = top + line.height > 0 && top < self.screen().max(1);
        is_on.then(|| Stay {
            at: self.name(spot),
            hold: Hold::Top(top),
        })
    }

    /// The first line that is on screen, or the block at the upper edge.
    fn first_line(&self) -> Stay {
        let mut next = self.heights.at(self.top);
        while let Some(block) = next {
            let top = self.heights.before(block).height - self.top;
            if top >= self.screen().max(1) {
                break;
            }
            let lines = self.laid(block).map(|laid| {
                let lines = &laid.lines;
                let row = lines.partition_point(|l| top + l.top + l.height <= 0);
                (laid, row)
            });
            if let Some((laid, row)) = lines.filter(|(laid, row)| *row < laid.lines.len()) {
                let [stop, _] = laid.row_ends(row);
                return Stay {
                    at: self.name(Spot { block, stop }),
                    hold: Hold::Top(top + laid.lines[laid.row_of(stop)].top),
                };
            }
            next = self.heights.below(block);
        }
        let Some(block) = self.heights.at(self.top) else {
            return START;
        };
        Stay {
            at: Pos {
                offset: self.slots[block].at as usize,
                affinity: Affinity::After,
            },
            hold: Hold::Top(self.heights.before(block).height - self.top),
        }
    }

    /// What is under a point, and stays there while its line changes its height.
    fn under(&self, point: Point) -> Stay {
        let Some(found) = self.hit(point) else {
            return self.first_line();
        };
        let laid = self.laid(found.spot.block);
        let Some(line) = laid.map(|laid| laid.lines[laid.row_of(found.spot.stop)]) else {
            return self.first_line();
        };
        let top = self.heights.before(found.spot.block).height + line.top - self.top;
        let y = units(point.y()).clamp(0, self.screen());
        Stay {
            at: self.name(found.spot),
            hold: Hold::Part {
                y,
                part: (y - top) as f32 / line.height as f32,
            },
        }
    }
}
