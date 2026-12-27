//! How one pane shows one document.

mod paged;
mod press;
mod previews;

use press::{Press, Touches};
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
    fonts::Book,
    frame::{Align, Anchor, Input, Progress, Report, Scroll, Stale, Stamp, UpdateError, ViewId},
    geometry::{Point, Size},
    heights::{Heights, Stretch},
    math::Definitions,
    numbers::{List, Numbers, Table},
    pages::{Cuts, Flow, Jump, Sheets},
    preview::Picture,
    query::{Found, Layout, Miss, Need, Spot},
    resources::Resources,
    reveal::Reveal,
    settings::{Mode, Settings, TableSource},
    source::model::What,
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
    /// A place for a caret in it, or the first one below it if it has none: a row of
    /// a replacement that begins above and ends below.
    at: Pos,
    /// How many rows it is above the one with that place.
    above: usize,
    hold: Hold,
    /// Where its text area stood. None when no line of a page was on screen.
    left: Option<f32>,
}

/// Where on the screen the line of a place goes.
#[derive(Clone, Copy, Debug)]
enum Hold {
    /// Its upper edge.
    Top(Units),
    /// The point that has this part of its height above it.
    Part {
        /// Its unzoomed x in this text area.
        x: f32,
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
            // In a margin the fraction can be arbitrarily large. Use
            // the usual bounded conversion before adding a coordinate.
            Self::Part { y, part, .. } => y - units(length(height) * part),
            Self::Align(Align::Start | Align::Nearest) => 0,
            Self::Align(Align::Center) => (screen - height) / 2,
            Self::Align(Align::End) => screen - height,
        }
    }
}

/// What was found out since the last update. The next one takes it, or in
/// [`Flow::Pages`] the one that releases the pointer.
///
/// **Invariants:** `heights` are right for the newest table. `doubts` are the
/// blocks with a known height that is not, and that have none in `heights`.
#[derive(Debug, Default)]
struct Aside {
    /// By [`View::prepare`], for the table of the view.
    laid: HashMap<usize, Arc<Laid>>,
    heights: HashMap<usize, (Units, Basis)>,
    cuts: HashMap<usize, Cuts>,
    /// How many of these are estimates in the view.
    known: usize,
    /// Every estimate before this block is in `heights`.
    next: usize,
    /// The one that the next update will have, if everything was read since the
    /// last one.
    table: Option<Table>,
    doubts: BTreeSet<usize>,
}

/// What an update takes that is new.
struct News {
    /// The blocks, or what follows.
    blocks: bool,
    /// The settings or the width.
    setting: bool,
    /// The numbers that were shown are not those of these formulas: there are other
    /// macros, or none was shown.
    numbers: bool,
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
    book: Option<Arc<Book>>,
    viewport: Size,
    /// The text area: its left edge in the viewport, and its width.
    area: (f32, f32),
    slots: Vec<Slot>,
    listed: Option<TextRevision>,
    heights: Heights,
    pub(crate) sheets: Option<Sheets>,
    /// The last page that was asked for, until the next movement. It is kept while
    /// there are no pages.
    ///
    /// **Invariant:** after an update with the pointer down it is not pending.
    jump: Option<Jump>,
    /// What the height of a block was found with. If that is an estimate, no
    /// numbers and no images.
    bases: Vec<Basis>,
    /// The version of the images that `bases` are of.
    pictures: u64,
    list: List,
    table: Table,
    /// While the pointer is down.
    press: Option<Press>,
    /// What the last update showed as source: the ranges that were asked for, the
    /// parts of each block where there are any, and these in the whole text.
    touches: Touches,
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
    above: 0,
    hold: Hold::Top(0),
    left: None,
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
            sheets: None,
            jump: None,
            book: None,
            viewport: Size::default(),
            area: (0.0, 0.0),
            slots: Vec::new(),
            listed: None,
            heights: Heights::default(),
            bases: Vec::new(),
            pictures: 0,
            list: List::default(),
            table: Table::default(),
            press: None,
            touches: Touches::default(),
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

        if matches!(input.scroll, Scroll::Page(_)) && input.settings.flow == Flow::Scroll {
            return Err(UpdateError::NoPages);
        }
        let (mut stay, anchor) = self.stay(doc, input);
        let without_anchor = self.listed.is_none() || self.sheets.is_some() && stay.left.is_none();
        self.is_news = self.stamp.is_none() || self.revision != have;
        let jump = self.jump;
        if input.scroll != Scroll::Keep {
            self.jump = None;
        }
        self.end_jump(input.pointer_down);
        // A text that cannot be followed has nothing of what was held.
        if input.pointer_down && anchor == Anchor::Kept {
            self.begin();
        } else {
            self.press = None;
        }
        let touches = self.kept(doc).unwrap_or_else(|| {
            self.press = None;
            let selected = input.selections.iter().map(|s| {
                let (anchor, head) = (s.anchor.offset, s.head.offset);
                anchor.min(head)..anchor.max(head)
            });
            Touches {
                main: selected.clone().next(),
                all: selected.chain(input.reveal.iter().cloned()).collect(),
            }
        });
        if self.press.is_none() || self.listed != Some(have) {
            self.release();
        }
        self.take_aside(&res.externals);
        res.fonts.trim();
        let news = self.settle(doc, res, input);
        if news.blocks || touches.all != self.touches.all {
            self.reveal(doc, &touches.all);
        }
        self.touches = touches;
        self.look_again(&res.externals);
        self.count(doc, res, news.numbers);
        self.previews(doc, res, input.now, news.setting);
        let scroll = match input.scroll {
            Scroll::To { at, align } => {
                let at = self.caret_at(doc, res, at);
                Scroll::To { at, align }
            }
            scroll => scroll,
        };
        if self.sheets.is_some() {
            self.place_pages(doc, res, scroll, stay, without_anchor);
        } else {
            if let Scroll::By(delta) = scroll
                && let Hold::Top(top) = &mut stay.hold
            {
                *top -= units(delta.y());
            }
            let old = self.top;
            if let Scroll::To { at, align } = scroll {
                let mut hold = Hold::Align(align);
                if align == Align::Nearest {
                    let (block, top, height) = self.line_of(doc, res, at, 0);
                    self.place(doc, res, stay);
                    let top = self.heights.before(block).height + top - self.top;
                    let below = top + height - self.screen();
                    hold = match (top < 0, below > 0) {
                        (true, _) => Hold::Align(Align::Start),
                        (false, true) => Hold::Align(Align::End),
                        (false, false) => Hold::Top(top),
                    };
                }
                stay = Stay {
                    at,
                    above: 0,
                    hold,
                    left: None,
                };
            }
            self.place(doc, res, stay);
            self.is_news |= self.top != old;
        }
        self.end_jump(input.pointer_down);
        self.is_news |= self.sheets.is_some() && self.jump != jump;
        self.choose_side();
        self.drop_far();
        if let Some(press) = &mut self.press {
            press.trim(&res.externals);
        }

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
            scroll: self.scroll_state(total, unread),
            next_update: match self.press {
                Some(_) => None,
                None => self.both().filter_map(Picture::next).min(),
            },
            remaining: self.remaining(),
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
        self.press = None;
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
        if let Some(number) = need.page() {
            let s = self
                .sheets
                .as_ref()
                .expect("the page belongs to this stamp");
            let missing: Vec<_> = s
                .parts(number, true)
                .map(|p| p.block)
                .filter(|i| self.laid(*i).is_none())
                .collect();
            for block in missing {
                self.prepare_block(doc, res, block);
            }
        } else {
            while let Some(block) = need.missing(self) {
                self.prepare_block(doc, res, block);
            }
        }
        Ok(())
    }

    fn prepare_block(&mut self, doc: &Document, res: &mut Resources, block: usize) {
        let laid = self.lay_out(doc, res, block, false);
        // A page prepared for painting already has its cuts. Rebuilding
        // just the glyphs need not start a reflow at the next update.
        if self.sheets.is_none() || self.heights.get(block).guesses > 0 {
            self.set_aside(block, &laid);
        }
        self.aside.laid.insert(block, Arc::new(laid));
    }

    /// Reads what is left of the formulas that can have a number, and then finds
    /// the heights of more blocks, from the top: up to `blocks` formulas and
    /// blocks together. What it finds enters with the next update, and no answer
    /// changes before. In [`Flow::Pages`] heights wait until the pointer is up.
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
        Ok(Progress {
            remaining: self.remaining(),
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

    pub(crate) fn painting(&self) -> (&Settings, Size, &Arc<Book>) {
        let (settings, _) = self.settings.as_ref().expect("the view was updated");
        (
            settings,
            self.viewport,
            self.book.as_ref().expect("the view was updated"),
        )
    }

    pub(crate) fn slots(&self) -> &[Slot] {
        &self.slots
    }

    /// The blocks that are laid out around the viewport in scroll flow, each with
    /// its place on the screen, in the order of the text.
    pub(crate) fn around(&self) -> impl Iterator<Item = (usize, Units, &Laid)> {
        // Not what was prepared since the last update.
        let laid = |block: usize| self.laid.get(&self.slots[block].id);
        let first = std::iter::successors(self.heights.at(self.top), move |block| {
            self.heights.above(*block).filter(|b| laid(*b).is_some())
        });
        let blocks = std::iter::successors(first.last(), |block| self.heights.below(*block));
        blocks.map_while(move |block| {
            let top = self.heights.before(block).height - self.top;
            Some((block, top, laid(block)?.as_ref()))
        })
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
            assert!(self.is_as_held(basis), "{block}");
            let waits = self.heights.get(block).waits;
            assert_eq!(waits, u32::from(!is_guess && basis.is_waiting()), "{block}");
            if let Some(laid) = self.laid(block) {
                assert!(self.agrees(&self.table, block, &laid.basis), "{block}");
                assert!(self.is_as_held(&laid.basis), "{block}");
            }
            if let Some((_, basis)) = self.aside.heights.get(&block) {
                assert!(self.agrees(self.newest(), block, basis), "{block}");
                known += usize::from(is_guess);
            } else if !self.agrees(self.newest(), block, basis) {
                doubts.insert(block);
            }
        }
        assert_eq!((known, &doubts), (self.aside.known, &self.aside.doubts));
        let is_pending = |jump: Jump| jump.state == crate::JumpState::Pending;
        assert!(self.press.is_none() || !self.jump.is_some_and(is_pending));
        if self.press.is_none()
            && let Some(sheets) = &self.sheets
        {
            assert_eq!(sheets.numbers(), sheets.near());
        }
    }

    /// Whether a preview shows something from before.
    #[cfg(test)]
    pub(crate) fn is_past(&self) -> bool {
        self.both().any(Picture::is_past)
    }

    /// The states of the companion and the float, also if they are not on screen.
    #[cfg(test)]
    pub(crate) fn states(&self) -> [Option<crate::PreviewState>; 2] {
        [&self.companion, &self.float].map(|one| one.as_ref().and_then(Picture::state))
    }

    /// The blocks that are laid out, for tests.
    #[cfg(test)]
    pub(crate) fn held(&self) -> usize {
        self.laid.len()
    }

    /// A place in the line that the next update keeps.
    #[cfg(test)]
    pub(crate) fn stays(&self) -> Pos {
        self.standing(self.head).at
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

    /// Takes what was found out since the last update. If something is held, only
    /// what goes with that. Heights would move held sheets, so there they wait
    /// for the release. A block that comes into view is measured anyway.
    fn take_aside(&mut self, externals: &Externals) {
        let mut aside = std::mem::take(&mut self.aside);
        if self.is_held() {
            let laid = std::mem::take(&mut aside.laid);
            self.aside = aside;
            aside = Aside {
                laid,
                ..Aside::default()
            };
        }
        self.is_news |= !aside.laid.is_empty();
        for (block, (height, basis)) in aside.heights {
            if !self.fits(block, &basis, externals) {
                continue;
            }
            self.is_news |= self.heights.set(block, height, basis.is_waiting());
            if let Some(sheets) = &mut self.sheets {
                sheets.change(block, aside.cuts.remove(&block));
            }
            self.bases[block] = basis;
        }
        for (block, laid) in aside.laid {
            if self.fits(block, &laid.basis, externals) {
                self.laid.insert(self.slots[block].id, laid);
            }
        }
    }

    /// Whether what was drawn with `basis` before the press can be shown after it.
    /// It is then held too.
    fn fits(&mut self, block: usize, basis: &Basis, externals: &Externals) -> bool {
        let fits = self.press.is_none()
            || self.agrees(&self.table, block, basis) && self.is_now(basis, externals);
        if fits && let Some(press) = &mut self.press {
            press.note(basis);
        }
        fits
    }

    /// Takes the settings, the width and the blocks.
    fn settle(&mut self, doc: &Document, res: &mut Resources, input: &Input<'_>) -> News {
        let was_source = self.is_source();
        let metrics = &input.settings.metrics;
        let wide = input.viewport.width();
        let room = (wide - 2.0 * metrics.margin.get()).max(0.0);
        let width = room.min(metrics.column.get());
        let area = match input.settings.flow {
            Flow::Scroll => {
                self.sheets = None;
                ((wide - width) * 0.5, width)
            }
            Flow::Pages(paper) => {
                match &mut self.sheets {
                    Some(s)
                        if s.paper.width() == paper.width()
                            && s.paper.height() == paper.height() =>
                    {
                        self.is_news |= s.paper != paper;
                        s.arrange(paper, input.viewport);
                        if let Some((settings, _)) = &mut self.settings {
                            settings.flow = input.settings.flow;
                        }
                    }
                    _ => self.sheets = Some(Sheets::new(paper, input.viewport)),
                }
                (0.0, paper.width())
            }
        };
        // A change of ink changes the answer to paint, never a height or a shot.
        if let Some((settings, _)) = &mut self.settings {
            self.is_news |= settings.palette != input.settings.palette;
            settings.palette = input.settings.palette;
        }
        let same_fonts = self
            .book
            .as_ref()
            .is_some_and(|b| Arc::ptr_eq(b, &res.fonts.book));
        let has_same = |old: &(Settings, Definitions)| old.0 == *input.settings;
        let is_set = same_fonts && self.settings.as_ref().is_some_and(has_same);
        let mut says_other = false;
        if !is_set {
            self.book = Some(Arc::clone(&res.fonts.book));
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
        News {
            blocks: is_other,
            setting: anew,
            numbers: says_other || was_source,
        }
    }

    /// Takes the blocks of `doc`. Those that were there before keep their
    /// height, if `anew` does not say otherwise, and what their formulas say, if
    /// the macros are the same. O(blocks).
    fn list(&mut self, doc: &Document, anew: bool, says_other: bool) {
        // What still waits there is of the blocks before.
        self.aside = Aside::default();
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
                    own.push(self.guess(guess).into());
                    bases.push(Basis::default());
                }
            }
        }
        if let Some(sheets) = &mut self.sheets {
            let from = new
                .iter()
                .enumerate()
                .map(|pair| before(pair).filter(|_| !anew));
            sheets.reorder(from, &own);
        }
        let before = |i| before((i, &new[i])).filter(|_| !says_other);
        let blocks = new.iter().enumerate();
        let blocks = blocks.map(|(i, block)| (before(i), &*block.body));
        let list = List::new(&self.list, area.definitions, blocks);
        if self.press.is_some() {
            let table = std::mem::take(&mut self.table);
            self.table = table.carried(&self.list, &list, (0..new.len()).map(before));
        }
        self.list = list;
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
    fn reveal(&mut self, doc: &Document, touches: &[Range<usize>]) {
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
            if let Some(sheets) = &mut self.sheets {
                sheets.change(block, None);
            }
            match self.guess(guess) {
                // What it was is nearer than a guess.
                Guess::About(_) if self.heights.get(block).height > 0 => self.heights.doubt(block),
                next => self.heights.guessed(block, next),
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
        (self.reveals, self.revealed) = (new, revealed);
    }

    /// How many blocks [`Self::advance`] still has to lay out. Those that it has
    /// and that wait for the release do not count, so a host that goes on until
    /// nothing remains comes to an end also while the pointer is down.
    fn remaining(&self) -> usize {
        let guesses = self.heights.total().guesses as usize;
        guesses - self.aside.known + self.aside.doubts.len()
    }

    /// How many formulas have to be read before every number is known. `Source`
    /// shows none.
    fn unread(&self) -> usize {
        match self.is_source() {
            true => 0,
            false => self.list.unread(),
        }
    }

    /// Whether the formulas that were read can say another thing than the table.
    fn has_other_numbers(&self) -> bool {
        !self.is_source() && self.list.is_new()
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
    /// its height becomes an estimate. O(blocks + entries), if there is news. While
    /// the pointer is down the table stays, if it `is_new` that is not one of before.
    fn count(&mut self, doc: &Document, res: &mut Resources, is_new: bool) {
        for _ in 0..self.ahead {
            if !self.read(doc, res) {
                break;
            }
        }
        if !self.has_other_numbers() || self.press.is_some() && !is_new {
            return;
        }
        self.table = self.list.table();
        self.list.seen();
        self.aside = Aside::default();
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
        if let Some(sheets) = &mut self.sheets {
            sheets.change(block, None);
        }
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
        if self.pictures == externals.version() || self.press.is_some() {
            return;
        }
        self.pictures = externals.version();
        for block in 0..self.slots.len() {
            if !self.is_now(&self.bases[block], externals) {
                self.doubt(block);
                self.is_news = true;
            }
        }
        let before = self.laid.len();
        let is_now = |basis: &Basis| basis.externals.iter().all(|seen| externals.is_now(seen));
        self.laid.retain(|_, laid| is_now(&laid.basis));
        self.is_news |= self.laid.len() < before;
    }

    /// What the host should load, first what is on screen.
    fn wanted(&self, externals: &Externals) -> Vec<ExternalId> {
        let blocks = self.heights.at(self.top);
        let blocks = std::iter::successors(blocks, |block| self.heights.below(*block));
        let end = self.top + self.screen();
        let blocks = blocks.take_while(|block| self.heights.before(*block).height < end);
        let paged = self
            .sheets
            .iter()
            .flat_map(|s| s.visible().flat_map(|n| s.parts(n, false)))
            .map(|part| part.block);
        let blocks = blocks
            .take(if self.sheets.is_some() { 0 } else { usize::MAX })
            .chain(paged);
        // What came into view while the pointer is down has only a layout.
        let basis = |block| {
            self.laid(block)
                .map_or(&self.bases[block], |laid| &laid.basis)
        };
        let seen = blocks.flat_map(|block| basis(block).externals.iter());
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
        let is_done = !self.has_other_numbers() || self.aside.table.is_some();
        if is_done || self.press.is_some() {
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
        // A late answer may have changed the size of an image since the
        // update that broke this page. Recreate an evicted layout with the
        // sizes that made those cuts. The next update sees the new sizes.
        let saved = (!is_ahead
            && self.sheets.is_some()
            && self.press.is_none()
            && self.pictures != res.externals.version())
        .then(|| {
            self.bases[block]
                .externals
                .iter()
                .map(|seen| (seen.id, seen.look))
                .collect()
        });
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
            looks: self.looks().or(saved.as_ref()),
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
        let laid = lay_out(res, &area, &given, source, body);
        if let Some(press) = &mut self.press {
            press.note(&laid.basis);
        }
        laid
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
        if self.heights.get(block).guesses == 0 {
            return laid;
        }
        // One that was prepared can be here without its height, and the height of one
        // that comes to held sheets waits.
        if !self.is_held() {
            let is_waiting = laid.basis.is_waiting();
            self.is_news |= self.heights.set(block, laid.height, is_waiting);
            if let Some(sheets) = &mut self.sheets {
                sheets.change(block, Some(Cuts::of(&laid)));
            }
            self.bases[block] = laid.basis.clone();
            // It can have been found ahead, and wait for the release. Then it
            // is found again if the numbers of the release are other ones.
            if self.aside.heights.remove(&block).is_some() {
                self.aside.cuts.remove(&block);
                self.aside.known -= 1;
            }
            if !self.agrees(self.newest(), block, &laid.basis) {
                self.aside.doubts.insert(block);
            }
        } else if !self.aside.heights.contains_key(&block) {
            self.set_aside(block, &laid);
        }
        laid
    }

    /// Where the caret of `at` stands, which can be in another block: a movement goes to
    /// the caret. Lays out what lies between.
    fn caret_at(&mut self, doc: &Document, res: &mut Resources, at: Pos) -> Pos {
        loop {
            match self.spot(at) {
                Ok(spot) => return self.name(spot),
                // It is laid out then, so this ends.
                Err(Miss::Block(block)) => {
                    self.lay(doc, res, block);
                }
                Err(Miss::Nowhere) => return at,
            }
        }
    }

    /// The block of a place, and in it the upper edge and the height of the line
    /// there, or of the one so many rows above it in the same replacement. A block
    /// without lines counts as one. One without height shows nothing, and is not laid
    /// out.
    fn line_of(
        &mut self,
        doc: &Document,
        res: &mut Resources,
        at: Pos,
        above: usize,
    ) -> (usize, Units, Units) {
        let block = self.block_at(at.offset);
        if self.heights.get(block).height == 0 {
            return (block, 0, 0);
        }
        let laid = self.lay(doc, res, block);
        if laid.lines.is_empty() {
            return (block, 0, laid.height);
        }
        let offset = at.offset - self.slots[block].at as usize;
        let line = laid.lines[laid.row_above(laid.stop(Pos { offset, ..at }), above)];
        (block, line.top, line.height)
    }

    /// Lays out the screen so that `stay` holds, or as nearly as the ends of the
    /// text allow.
    fn place(&mut self, doc: &Document, res: &mut Resources, stay: Stay) {
        let (mut block, top, height) = self.line_of(doc, res, stay.at, stay.above);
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
        if self.sheets.is_some() {
            self.aside.cuts.insert(block, Cuts::of(laid));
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
        let map = self.row_map(spot.block, line.top);
        let top = units(map.at(line.top));
        let is_on = units(map.at(line.top + line.height)) > 0
            && top < self.screen().max(1)
            && map.x < self.viewport.width().max(1.0)
            && map.left(self.area.1) >= 0.0;
        is_on.then(|| Stay {
            at: self.name(spot),
            above: 0,
            hold: Hold::Top(top),
            left: Some(map.x),
        })
    }

    /// The first line that is on screen, or else the nearest one on a sheet or the
    /// block at the upper edge.
    fn first_line(&self) -> Stay {
        if let Some(sheets) = &self.sheets {
            for part in sheets.visible().flat_map(|n| sheets.parts(n, false)) {
                if let Some(laid) = self.laid(part.block)
                    && let Some(row) = laid.rows_in(part.map.in_view(self.screen())).next()
                    && let Some(stay) = self.line(part.block, row)
                {
                    return stay;
                }
            }
            // Between two sheets, or on one where all lines are off the screen.
            let near = self.hit(Point::default());
            let near = near.and_then(|found| self.line(found.spot.block, found.row));
            return near.unwrap_or(START);
        }
        let mut next = self.heights.at(self.top);
        while let Some(block) = next {
            let top = self.heights.before(block).height - self.top;
            if top >= self.screen().max(1) {
                break;
            }
            let laid = self.laid(block);
            let row = laid.and_then(|laid| laid.rows_in(-top..Units::MAX).next());
            if let Some(stay) = row.and_then(|row| self.line(block, row)) {
                return stay;
            }
            next = self.heights.below(block);
        }
        let Some(block) = self.heights.at(self.top) else {
            return START;
        };
        // All lines of it can be above, with a preview or the end of a panel on
        // screen.
        let rows = self.laid(block).map_or(0, |laid| laid.lines.len());
        let last = rows.checked_sub(1).and_then(|row| self.line(block, row));
        last.unwrap_or_else(|| Stay {
            at: Pos {
                offset: self.slots[block].at as usize,
                affinity: Affinity::After,
            },
            above: 0,
            hold: Hold::Top(self.heights.before(block).height - self.top),
            left: None,
        })
    }

    /// A row of a block that is laid out, where it is now.
    fn line(&self, block: usize, row: usize) -> Option<Stay> {
        let laid = self.laid(block)?;
        let [stop, _] = laid.row_ends(row);
        let y = laid.lines[row].top;
        let map = self.row_map(block, y);
        let top = units(map.at(y));
        Some(Stay {
            at: self.name(Spot { block, stop }),
            above: laid.row_of(stop).saturating_sub(row),
            hold: Hold::Top(top),
            left: Some(map.x),
        })
    }

    /// What is under a point, and stays there while its line changes its height.
    fn under(&self, point: Point) -> Stay {
        let Some(found) = self.hit(point) else {
            return self.first_line();
        };
        let Found { spot, row, .. } = found;
        let Some(laid) = self.laid(spot.block) else {
            return self.first_line();
        };
        // The nearest place for a caret can be in another row.
        let (stop, above) = match laid.row_of(spot.stop) == row {
            true => (spot.stop, 0),
            false => {
                let [stop, _] = laid.row_ends(row);
                (stop, laid.row_of(stop).saturating_sub(row))
            }
        };
        let line = laid.lines[row];
        let map = self.row_map(spot.block, line.top);
        let top = units(map.at(line.top));
        let y = units(point.y()).clamp(0, self.screen());
        Stay {
            at: self.name(Spot { stop, ..spot }),
            above,
            left: Some(map.x),
            hold: Hold::Part {
                x: map.local(point).0,
                y,
                part: (y - top) as f32 / (line.height as f32 * map.scale),
            },
        }
    }
}
