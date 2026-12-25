//! How one pane shows one document.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    ops::Range,
    sync::Arc,
};

use crate::{
    block::{Area, Basis, Given, Guess, Laid, Room, Units, lay_out, length, units},
    changes::{Affinity, Pos},
    document::{Block, BlockId, Document, DocumentId, TextRevision},
    externals::{ExternalId, Externals},
    frame::{
        Align, Anchor, Input, Millis, Progress, Report, Scroll, ScrollState, Stale, Stamp,
        UpdateError, ViewId,
    },
    geometry::{Point, Rect, Size},
    heights::{Heights, Stretch},
    math::Definitions,
    numbers::{List, Numbers, Table},
    preview::{Picture, Place, PreviewState, Shot, Subject},
    query::{Layout, Need, Spot},
    resources::Resources,
    reveal::Reveal,
    settings::{Mode, Settings, TableSource},
    source::model::{Body, What},
    stops::Stop,
};

/// How many formulas an update reads for their numbers, beside those that it
/// draws.
const READ_AHEAD: usize = 64;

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
    heights: HashMap<usize, (Units, Basis)>,
    /// How many of these are estimates in the view.
    known: usize,
    /// Every estimate before this block is in `heights`.
    next: usize,
    /// The one that the next update will have, if everything was read since the
    /// last one.
    table: Option<Table>,
    doubts: BTreeSet<usize>,
}

/// Whether all images and diagrams still look as they did in this layout.
fn is_now(basis: &Basis, externals: &Externals) -> bool {
    basis.externals.iter().all(|seen| externals.is_now(seen))
}

/// How one pane shows one document.
///
/// It belongs to one document for life. It keeps the layout of what is on screen
/// and about one screen on either side, and a height for every block.
///
/// **Invariants:**
/// - `slots`, `bases` and `heights` have the same length. `slots` are the blocks of
///   the text at `listed`, and `list` has the formulas of the same text.
/// - A layout in `laid`, and a height that is known, are what `table` and `reveals`
///   lead to.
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
    /// What the height of a block was found with. If that is an estimate, no
    /// numbers and no images.
    bases: Vec<Basis>,
    /// The version of the images that `bases` are of.
    pictures: u64,
    list: List,
    table: Table,
    /// What the last update showed as source: the ranges that were asked for, the
    /// parts of each block where there are any, and these in the whole text.
    touches: Vec<Range<usize>>,
    reveals: Vec<(usize, Reveal)>,
    revealed: Vec<Range<usize>>,
    /// Of what the main selection is inside of: below its source, and beside the
    /// line. They are of the text of the last update.
    companion: Option<Picture>,
    float: Option<Picture>,
    /// Whether that one stands above its line.
    is_above: bool,
    /// The block with a room for the companion.
    room: Option<(usize, Room)>,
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

/// What is source of a block, by a list that ascends. O(log its length).
fn part_of(reveals: &[(usize, Reveal)], block: usize) -> &Reveal {
    let found = reveals.binary_search_by_key(&block, |r| r.0);
    found.map_or(&Reveal::Nothing, |i| &reveals[i].1)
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
            bases: Vec::new(),
            pictures: 0,
            list: List::default(),
            table: Table::default(),
            touches: Vec::new(),
            reveals: Vec::new(),
            revealed: Vec::new(),
            companion: None,
            float: None,
            is_above: false,
            room: None,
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
        let offsets = ends.chain(to).map(|at| at.offset);
        let offsets = offsets.chain(input.reveal.iter().flat_map(|r| [r.start, r.end]));
        let wrong = |at: &usize| !doc.text().is_char_boundary(*at);
        if let Some(offset) = { offsets }.find(wrong) {
            return Err(UpdateError::Offset { offset });
        }
        if let Some(index) = input.reveal.iter().position(|r| r.start > r.end) {
            return Err(UpdateError::Backwards { index });
        }

        let (mut stay, anchor) = self.stay(doc, input);
        self.is_news = self.stamp.is_none() || self.revision != have;
        self.take_aside();
        res.fonts.trim();
        let is_other = self.settle(doc, res, input);
        let selected = input.selections.iter().map(|s| {
            let (anchor, head) = (s.anchor.offset, s.head.offset);
            anchor.min(head)..anchor.max(head)
        });
        let touches: Vec<_> = selected.chain(input.reveal.iter().cloned()).collect();
        if is_other || touches != self.touches {
            self.reveal(doc, touches);
        }
        self.look_again(&res.externals);
        self.count(doc, res);
        self.previews(doc, res, input);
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
        self.choose_side();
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
                exact: total.is_exact() && unread == 0,
            },
            next_update: self.both().filter_map(Picture::next).min(),
            remaining: total.guesses as usize,
            unread,
            wanted: self.wanted(&res.externals),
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
        (self.companion, self.float) = (None, None);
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
            wanted: self.wanted(&res.externals),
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

    /// All that is shown as source, ascending. Two of them do not meet.
    pub(crate) fn revealed(&self) -> &[Range<usize>] {
        &self.revealed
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
    pub(crate) fn used(&self, block: usize) -> &[crate::numbers::Used] {
        &self.bases[block].used
    }

    /// What the invariants of the view and of [`Aside`] say about numbers.
    #[cfg(test)]
    pub(crate) fn assert_sound(&self) {
        let (mut known, mut doubts) = (0, BTreeSet::new());
        for block in 0..self.slots.len() {
            let basis = &self.bases[block];
            let is_guess = self.heights.get(block).guesses > 0;
            assert!(!is_guess || basis.used.is_empty() && basis.externals.is_empty());
            assert!(self.agrees(&self.table, block, basis), "{block}");
            let waits = self.heights.get(block).waits;
            assert_eq!(waits, u32::from(!is_guess && basis.is_waiting()), "{block}");
            if let Some(laid) = self.laid(block) {
                assert!(self.agrees(&self.table, block, &laid.basis), "{block}");
            }
            if let Some((_, basis)) = self.aside.heights.get(&block) {
                assert!(self.agrees(self.newest(), block, basis), "{block}");
                known += usize::from(is_guess);
            } else if !self.agrees(self.newest(), block, basis) {
                doubts.insert(block);
            }
        }
        assert_eq!((known, &doubts), (self.aside.known, &self.aside.doubts));
    }

    /// Whether a preview shows something from before.
    #[cfg(test)]
    pub(crate) fn is_past(&self) -> bool {
        self.both().any(Picture::is_past)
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
        for (block, (height, basis)) in aside.heights {
            self.is_news |= self.heights.set(block, height, basis.is_waiting());
            self.bases[block] = basis;
        }
        for (block, laid) in aside.laid {
            self.laid.insert(self.slots[block].id, laid);
        }
    }

    /// Takes the settings, the width and the blocks. Whether one of them is new.
    fn settle(&mut self, doc: &Document, res: &mut Resources, input: &Input<'_>) -> bool {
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
        let anew = !is_set || self.area.1 != area.1;
        self.is_news |= anew || self.area != area || self.viewport != input.viewport;
        (self.area, self.viewport) = (area, input.viewport);
        if anew {
            self.laid.clear();
            (self.companion, self.float) = (None, None);
        }
        let is_other = anew || self.listed != Some(doc.revision());
        if is_other {
            self.list(doc, anew, says_other);
        }
        is_other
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
        let mut bases = Vec::with_capacity(new.len());
        let mut reveals = std::mem::take(&mut self.reveals).into_iter().peekable();
        for (i, block) in new.iter().enumerate() {
            match before((i, block)).filter(|_| !anew) {
                Some(before) => {
                    own.push(self.heights.get(before));
                    bases.push(std::mem::take(&mut self.bases[before]));
                    // Blocks that were there before keep their order.
                    while reveals.next_if(|r| r.0 < before).is_some() {}
                    let reveal = reveals.next_if(|r| r.0 == before);
                    self.reveals.extend(reveal.map(|(_, reveal)| (i, reveal)));
                }
                None => {
                    let guess = area.guess(doc.source(block), &block.body, &Reveal::Nothing);
                    own.push(guess.into());
                    bases.push(Basis::default());
                }
            }
        }
        let blocks = new.iter().enumerate().map(|(i, block)| {
            let before = before((i, block)).filter(|_| !says_other);
            (before, &*block.body)
        });
        self.list = List::new(&self.list, area.definitions, blocks);
        let mut rooms = bases.iter().enumerate();
        self.room = rooms.find_map(|(block, basis)| Some((block, basis.room?)));
        self.bases = bases;
        self.heights = Heights::new(own);
        let slots = new.iter().map(|b| Slot { id: b.id, at: b.at });
        self.slots = slots.collect();
        self.listed = Some(doc.revision());
    }

    /// Finds which parts of the blocks are source if `touches` are touched. A block
    /// that is shown otherwise than before loses its layout, and its height becomes
    /// an estimate. O(n log n) for the n blocks that are touched, and that were.
    fn reveal(&mut self, doc: &Document, touches: Vec<Range<usize>>) {
        let (settings, definitions) = self.settings.as_ref().expect("taken before");
        let mode = settings.mode;
        let by_cell = settings.table == TableSource::Cell;
        let blocks = |i: usize| {
            let (first, last) = (touches[i].start, touches[i].end);
            self.block_at(first)..=self.block_at(last)
        };
        let of_touch = |i| blocks(i).map(move |block| (block, i));
        let count = if mode == Mode::Live { touches.len() } else { 0 };
        let mut own: Vec<(usize, usize)> = (0..count).flat_map(of_touch).collect();
        own.sort_unstable();
        let new = own.chunk_by(|a, b| a.0 == b.0).map(|same| {
            let block = &doc.blocks()[same[0].0];
            let own: Vec<_> = same.iter().map(|(_, i)| touches[*i].clone()).collect();
            let (source, at) = (doc.source(block), block.at as usize);
            let reveal = Reveal::new(source, &block.body, at, &own, by_cell);
            (same[0].0, reveal)
        });
        let new: Vec<_> = new
            .filter(|(_, reveal)| *reveal != Reveal::Nothing)
            .collect();

        let area = Area {
            settings,
            definitions,
            width: self.area.1,
        };
        let mut both: Vec<usize> = self.reveals.iter().chain(&new).map(|r| r.0).collect();
        both.sort_unstable();
        both.dedup();
        both.retain(|block| *part_of(&self.reveals, *block) != *part_of(&new, *block));
        let changed = both.into_iter().map(|i| {
            let (block, reveal) = (&doc.blocks()[i], part_of(&new, i));
            (i, area.guess(doc.source(block), &block.body, reveal))
        });
        for (block, guess) in changed.collect::<Vec<_>>() {
            match guess {
                // What it was is nearer than a guess.
                Guess::About(_) if self.heights.get(block).height > 0 => self.heights.doubt(block),
                _ => self.heights.guessed(block, guess),
            }
            self.bases[block] = Basis {
                reveal: part_of(&new, block).clone(),
                room: self.room_of(block),
                ..Basis::default()
            };
            self.laid.remove(&self.slots[block].id);
            self.is_news = true;
        }

        let mut revealed: Vec<Range<usize>> = Vec::new();
        if mode == Mode::Source {
            revealed.push(0..doc.text().len());
        }
        for (block, reveal) in &new {
            let block = &doc.blocks()[*block];
            let at = block.at as usize;
            for part in reveal.parts(block.body.len) {
                let part = at + part.start as usize..at + part.end as usize;
                match revealed.last_mut() {
                    Some(last) if last.end == part.start => last.end = part.end,
                    _ => revealed.push(part),
                }
            }
        }
        (self.touches, self.reveals, self.revealed) = (touches, new, revealed);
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
            if !self.agrees(&self.table, block, &self.bases[block]) {
                self.doubt(block);
            }
            let id = self.slots[block].id;
            let laid = self.laid.get(&id);
            if laid.is_some_and(|laid| !self.agrees(&self.table, block, &laid.basis)) {
                self.laid.remove(&id);
            }
        }
    }

    /// Makes the height of a block an estimate.
    fn doubt(&mut self, block: usize) {
        self.heights.doubt(block);
        self.bases[block] = Basis {
            reveal: std::mem::take(&mut self.bases[block].reveal),
            room: self.bases[block].room,
            ..Basis::default()
        };
    }

    /// Finds the blocks with an image or a diagram that looks otherwise now. They
    /// lose their layout, and their height becomes an estimate. O(blocks) if one
    /// looks otherwise anywhere, else O(1).
    fn look_again(&mut self, externals: &Externals) {
        if self.pictures == externals.version() {
            return;
        }
        self.pictures = externals.version();
        let is_now = |basis: &Basis| is_now(basis, externals);
        for block in 0..self.slots.len() {
            if !is_now(&self.bases[block]) {
                self.doubt(block);
                self.is_news = true;
            }
        }
        let before = self.laid.len();
        self.laid.retain(|_, laid| is_now(&laid.basis));
        self.is_news |= self.laid.len() < before;
    }

    fn both(&self) -> impl Iterator<Item = &Picture> {
        self.companion.iter().chain(&self.float)
    }

    /// Finds what the main selection is inside of, and draws the previews of it.
    /// The block of the companion then has a room for it.
    fn previews(&mut self, doc: &Document, res: &mut Resources, input: &Input<'_>) {
        let subjects = match (input.settings.mode, input.selections.first()) {
            (Mode::Live, Some(main)) if !self.slots.is_empty() => {
                let (a, b) = (main.anchor.offset, main.head.offset);
                self.subjects(doc, &(a.min(b)..a.max(b)))
            }
            _ => [None, None],
        };
        let [below, beside] = subjects;
        let [was_below, was_beside] = [self.companion.take(), self.float.take()];
        let looks = [&was_below, &was_beside].map(|one| one.as_ref().map(Picture::look));
        let width = self.area.1;
        let panel = (width - 2.0 * input.settings.metrics.padding.get()).max(0.0);
        self.companion = self.picture(doc, res, was_below, below, input.now, width);
        self.float = self.picture(doc, res, was_beside, beside, input.now, panel);
        let new = [&self.companion, &self.float].map(|one| one.as_ref().map(Picture::look));
        self.is_news |= looks != new;

        let line = units(input.settings.metrics.text.line);
        let room = self.companion.as_ref().and_then(|one| {
            let state = one.state()?;
            let room = Room {
                after: one.place.subject.range.end,
                height: one.shot().map_or(line, |shot| shot.laid.height),
                // In a table that is shown an image can wait.
                is_waiting: state == PreviewState::Waiting || one.last().basis.is_waiting(),
            };
            Some((one.place.block, room))
        });
        let old = std::mem::replace(&mut self.room, room);
        for block in [old, room].into_iter().flatten().map(|(block, _)| block) {
            let room = self.room_of(block);
            if self.bases[block].room != room {
                self.doubt(block);
                self.bases[block].room = room;
                self.laid.remove(&self.slots[block].id);
                self.is_news = true;
            }
        }
    }

    /// The subject of the companion and that of the float.
    fn subjects(&self, doc: &Document, main: &Range<usize>) -> [Option<Place>; 2] {
        let block = self.block_at(main.start);
        let own = &doc.blocks()[block];
        let (source, body, at) = (doc.source(own), &own.body, own.at as usize);
        let reveal = part_of(&self.reveals, block);
        let place = |subject| Place {
            subject,
            block,
            id: own.id,
            at,
            depth: body.path.len(),
        };
        [
            Subject::companion(source, body, reveal, at, main).map(place),
            Subject::float(body, at, main).map(place),
        ]
    }

    /// The preview for a subject, of which `old` was the one of the last update.
    /// It is laid out if its source is another one and its time has come, or if
    /// something else of it changed. O(1) else, beside the length of its source.
    fn picture(
        &mut self,
        doc: &Document,
        res: &mut Resources,
        old: Option<Picture>,
        place: Option<Place>,
        now: Millis,
        width: f32,
    ) -> Option<Picture> {
        let place = place?;
        let source = &doc.text()[place.range()];
        // It is the same one if the old one, brought along, meets it.
        let old = old.filter(|old| {
            let range = old.place.range();
            let map = |offset, affinity| doc.map(self.revision, Pos { offset, affinity });
            let start = map(range.start, Affinity::Before);
            let end = map(range.end, Affinity::After);
            let meets = start.zip(end).is_some_and(|(start, end)| {
                let new = place.range();
                start.offset <= new.end && new.start <= end.offset
            });
            meets && old.place.subject.of == place.subject.of
        });
        // What the host says of the last try counts, also if the source is newer.
        let old = old.map(|old| match &old.asked {
            Some((block, body))
                if !old.is_of(source) && !is_now(&old.last().basis, &res.externals) =>
            {
                let laid = self.lay_alone(res, &place, block, body, width);
                old.answered(laid)
            }
            _ => old,
        });
        let own = &doc.blocks()[place.block];
        let block = doc.source(own);
        let old = match old {
            Some(old) if !old.is_of(source) && !old.is_due(now) => return Some(old.wait(place)),
            Some(old) if old.is_of(source) && self.holds(&old, &place, res) => {
                return Some(old.stay(place, doc.revision()));
            }
            old => old,
        };
        let laid = self.lay_alone(res, &place, block, &own.body, width);
        let last = Shot {
            revision: doc.revision(),
            at: place.at,
            laid: Arc::new(laid),
        };
        Some(Picture::new(old, place, (block, &own.body), now, last))
    }

    /// Whether the last try would lead to the same now, if the source is the same.
    fn holds(&self, picture: &Picture, place: &Place, res: &Resources) -> bool {
        let basis = &picture.last().basis;
        let numbers = Numbers {
            list: &self.list,
            table: &self.table,
            block: place.block,
        };
        let is_same = |old: &Place| (old.id, &old.subject) == (place.id, &place.subject);
        is_same(&picture.place)
            && (basis.used.is_empty() || numbers.agree(&basis.used))
            && is_now(basis, &res.externals)
    }

    /// Lays out a subject by itself.
    fn lay_alone(
        &mut self,
        res: &mut Resources,
        place: &Place,
        source: &str,
        body: &Body,
        width: f32,
    ) -> Laid {
        self.work += 1;
        let given = Given {
            document: &self.document,
            numbers: Numbers {
                list: &self.list,
                table: &self.table,
                block: place.block,
            },
            reveal: &Reveal::Nothing,
            room: None,
            only: Some(&place.subject),
        };
        let area = Area {
            width,
            ..self.area()
        };
        lay_out(res, &area, &given, source, body)
    }

    /// Where the float stands: it keeps its side while it fits there, and is below
    /// if it fits nowhere.
    fn choose_side(&mut self) {
        let fits = |rect: Rect| {
            let (top, bottom) = (units(rect.y), units(rect.y + rect.height));
            top >= 0 && bottom <= self.screen()
        };
        let [below, above] = [false, true].map(|is_above| self.float_at(is_above).map(fits));
        let is_above = above == Some(true) && (self.is_above || below != Some(true));
        self.is_news |= is_above != self.is_above;
        self.is_above = is_above;
    }

    /// The rectangle of the float on the screen, above its source or below it.
    /// `None` if no line of the source is on screen.
    fn float_at(&self, is_above: bool) -> Option<Rect> {
        let float = self.float.as_ref()?;
        float.state()?;
        let Place { subject, block, .. } = &float.place;
        let (area, laid) = (self.area(), self.laid(*block)?);
        let metrics = &area.settings.metrics;

        let shown = laid.shown.cover(subject.range.clone());
        let row = |at, side| laid.row_of(Stop { at, side });
        let rows = [
            row(shown.start, Affinity::After),
            row(shown.end, Affinity::Before),
        ];
        let top = self.heights.before(*block).height - self.top;
        let upper = top + laid.lines[rows[0]].top;
        let lower = top + laid.lines[rows[1]].top + laid.lines[rows[1]].height;
        if lower <= 0 || upper >= self.screen() {
            return None;
        }

        let padding = metrics.padding.get();
        // A mark is as wide as it is high.
        let mark = metrics.text.line;
        let (width, height) = float.shot().map_or((mark, mark), |shot| {
            let row = &shot.laid.sheet.rows[0];
            (row.right - row.left, length(shot.laid.height))
        });
        let width = (width + 2.0 * padding).min(area.width);
        let cells = laid.cells(rows[usize::from(!is_above)]).iter();
        let own = cells.filter(|cell| shown.contains(&cell.start));
        let left = own.map(|cell| cell.left).fold(f32::INFINITY, f32::min);
        let left = if left.is_finite() { left } else { 0.0 };
        Some(Rect {
            x: self.left() + left.min(area.width - width).max(0.0),
            y: match is_above {
                true => length(upper) - height,
                false => length(lower),
            },
            width,
            height,
        })
    }

    /// What the blocks are set with now.
    fn area(&self) -> Area<'_> {
        let (settings, definitions) = self.settings.as_ref().expect("the view was updated");
        Area {
            settings,
            definitions,
            width: self.area.1,
        }
    }

    /// The float with its rectangle, if it is on screen.
    pub(crate) fn float(&self) -> Option<(&Picture, Rect)> {
        let rect = self.float_at(self.is_above)?;
        let is_on = units(rect.y) < self.screen() && units(rect.y + rect.height) > 0;
        self.float.as_ref().filter(|_| is_on).map(|one| (one, rect))
    }

    /// The block with the room for the companion, and the room.
    pub(crate) fn room(&self) -> Option<(usize, Room)> {
        self.room
    }

    /// Where the room for the companion begins on the screen, if its block is laid
    /// out.
    pub(crate) fn companion_top(&self) -> Option<Units> {
        let (block, _) = self.room?;
        let room = self.laid(block)?.room;
        Some(self.heights.before(block).height - self.top + room)
    }

    /// The companion with its rectangle, if it is on screen.
    pub(crate) fn companion(&self) -> Option<(&Picture, Rect)> {
        let (_, room) = self.room?;
        let top = self.companion_top()?;
        let is_on = top < self.screen() && top + room.height > 0;
        let picture = self.companion.as_ref().filter(|_| is_on)?;
        let (left, width) = self.area().column(picture.place.depth);
        let rect = Rect {
            x: self.left() + left,
            y: length(top),
            width,
            height: length(room.height),
        };
        Some((picture, rect))
    }

    /// What the host should load, first what is on screen.
    fn wanted(&self, externals: &Externals) -> Vec<ExternalId> {
        let blocks = self.heights.at(self.top);
        let blocks = std::iter::successors(blocks, |block| self.heights.below(*block));
        let end = self.top + self.screen();
        let blocks = blocks.take_while(|block| self.heights.before(*block).height < end);
        let seen = blocks.flat_map(|block| self.bases[block].externals.iter());
        let own = self.companion().into_iter();
        let own = own.flat_map(|(one, _)| one.last().basis.externals.iter());
        let first = seen.chain(own).map(|seen| seen.id).collect();
        externals.wanted(&self.document, &first)
    }

    /// Whether a block that was drawn with `basis` is the same with `table`.
    fn agrees(&self, table: &Table, block: usize, basis: &Basis) -> bool {
        let list = &self.list;
        let numbers = Numbers { list, table, block };
        (basis.used.is_empty() || numbers.agree(&basis.used))
            && basis.reveal == *part_of(&self.reveals, block)
            && basis.room == self.room_of(block)
    }

    /// The room for the companion, if it is in this block.
    fn room_of(&self, block: usize) -> Option<Room> {
        let own = self.room.filter(|(of, _)| *of == block);
        own.map(|(_, room)| room)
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
        heights.retain(|block, (_, basis)| self.agrees(&table, *block, basis));
        let is_guess = |block: &usize| self.heights.get(*block).guesses > 0;
        aside.known = heights.keys().filter(|block| is_guess(block)).count();
        debug_assert_eq!(aside.next, 0, "no estimate was looked for before");
        let blocks = 0..self.slots.len();
        let wrong = blocks.filter(|block| !self.agrees(&table, *block, &self.bases[*block]));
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
        let given = Given {
            document: &self.document,
            numbers: Numbers {
                list: &self.list,
                table: match is_ahead {
                    true => self.newest(),
                    false => &self.table,
                },
                block,
            },
            reveal: part_of(&self.reveals, block),
            room: self.room_of(block),
            only: None,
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
        lay_out(res, &area, &given, source, body)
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
            let is_waiting = laid.basis.is_waiting();
            self.is_news |= self.heights.set(block, laid.height, is_waiting);
            self.bases[block] = laid.basis.clone();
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
        if !self.agrees(self.newest(), block, &laid.basis) {
            return;
        }
        let own = (laid.height, laid.basis.clone());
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
            let found = self.laid(block).and_then(|laid| {
                let row = laid.rows_in(-top..Units::MAX).next()?;
                Some((laid, row))
            });
            if let Some((laid, row)) = found {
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
