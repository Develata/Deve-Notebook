//! The editor owns the places. The renderer owns the document and the geometry.
//! A pane lends its last stamp for a question, never an unversioned offset.

use super::{CaretTo, Editor, InputError};
use crate::{Byte, Changes, Direction, Pos, Selection, Text, Unit, boundary::segments};
use deve_render::{
    Affinity::{self, After, Before},
    Document, DocumentError, Edit, Layout, ObjectKind, Passage, Plan, Point, Pos as Place,
    QueryError, Selection as Places, Stale, Stamp, Step, TextRevision, View,
};
use std::ops::Range;

/// How long after a press others' changes wait for the release, in milliseconds.
const HOLD: u64 = 10_000;

/// What an editor lends a pane for an update. Multiple panes share a document.
pub struct Frame<'a> {
    /// Pass this to the pane's view.
    pub document: &'a Document,
    /// In bytes of this document revision, with affinities.
    pub selection: Places,
    /// Pass this to the pane being dragged to hold its revealed ranges. While it
    /// is true, others' changes wait too, for 10 seconds at most.
    pub pointer_down: bool,
}

impl Frame<'_> {
    /// Follow the original neighbour of a hit from the given frame. For the
    /// current selection always read `selection` instead. Its range excludes
    /// new text inserted at an edge, even when a hit there follows the next
    /// letter. A different document or a place too old has no map.
    pub fn map(&self, from: &Stamp, place: Place) -> Option<Place> {
        if self.document.id() != from.document() {
            return None;
        }
        self.document.map(from.revision(), place)
    }
}

/// A key in a laid-out view. The editor supplies x for vertical movement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    /// Left on screen.
    Left,
    /// Right on screen.
    Right,
    /// Previous displayed stop in source order.
    Previous,
    /// Next displayed stop in source order.
    Next,
    /// Start of the visual line.
    LineStart,
    /// End of the visual line.
    LineEnd,
    /// Previous visual line.
    Up,
    /// Next visual line.
    Down,
    /// The start of the last displayed word, or the end of the next one.
    Word(Direction),
}

/// A pointer action on the text. Links are separate gestures of the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pointer {
    /// Press to start a new selection.
    Press,
    /// Press keeping the existing anchor.
    Extend,
    /// Press to select a word and drag by whole words.
    Word,
    /// Move while held.
    Drag,
}

/// When a pane cannot execute a command.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum VisualError {
    /// Ask again with a current view and stamp.
    #[error(transparent)]
    Stale(#[from] Stale),
    /// A missing block can be prepared by the host.
    #[error(transparent)]
    Query(#[from] QueryError),
    /// The pointer was released, cancelled or interrupted by another command.
    #[error("there is no pointer selection in progress")]
    NoPress,
    /// An ordinary edit failed.
    #[error(transparent)]
    Input(#[from] InputError),
}

#[derive(Clone, Copy)]
enum Drag {
    Plain,
    Word(Selection),
}

/// One root of the rope, for the byte offsets in the text *before* a change.
/// Never compared with the new text or used to decide the selection.
pub(super) struct State {
    doc: Document,
    before: Text,
    sides: Option<(Affinity, Affinity)>,
    x: Option<f32>,
    drag: Option<Drag>,
    /// How long others' changes wait for the end of the drag. It stays after a
    /// release as long as what waited for this press waits. None if no press has
    /// held that.
    until: Option<u64>,
    search: Option<Search>,
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("State")
            .field("revision", &self.doc.revision())
            .field("x", &self.x)
            .field("pointer_down", &self.drag.is_some())
            .finish_non_exhaustive()
    }
}

impl State {
    fn new(text: &Text, version: u64) -> Result<Self, DocumentError> {
        let len = text.len_bytes();
        if u32::try_from(len).is_err() {
            return Err(DocumentError::TooLong);
        }
        let mut source = String::new();
        source
            .try_reserve_exact(len)
            .map_err(|_| DocumentError::TooLong)?;
        for chunk in text.rope().chunks() {
            source.push_str(chunk);
        }
        Ok(Self {
            doc: Document::new(source, TextRevision(version))?,
            before: text.clone(),
            sides: None,
            x: None,
            drag: None,
            until: None,
            search: None,
        })
    }

    pub(super) fn advance(
        &mut self,
        step: &Changes,
        after: &Text,
        version: u64,
    ) -> Result<(), DocumentError> {
        let byte = |p| self.before.byte_of(p).expect("a step in this text").0;
        let edits: Vec<_> = step
            .hunks()
            .map(|h| Edit {
                range: byte(h.at)..byte(Pos(h.at.0 + h.deleted)),
                text: h.inserted,
            })
            .collect();
        self.doc
            .edit(self.doc.revision(), TextRevision(version), &edits)?;
        if let Some(Drag::Word(range)) = &mut self.drag {
            *range = range.carried(step, after);
        }
        self.sides = None;
        self.before = after.clone();
        Ok(())
    }

    fn places(&self, selection: Selection) -> Places {
        let Selection { anchor, head } = selection;
        let (a, h) = self.sides.unwrap_or_else(|| sides(selection));
        let at = |p, affinity| Place {
            offset: self.before.byte_of(p).expect("a place in the view").0,
            affinity,
        };
        Places {
            anchor: at(anchor, a),
            head: at(head, h),
        }
    }
}

fn sides(selection: Selection) -> (Affinity, Affinity) {
    match selection.anchor.cmp(&selection.head) {
        std::cmp::Ordering::Less => (After, Before),
        std::cmp::Ordering::Equal => (Before, Before),
        std::cmp::Ordering::Greater => (Before, After),
    }
}

/// Whether the line of a place goes from right to left.
fn runs_left(layout: &Layout<'_>, at: Place) -> Result<bool, QueryError> {
    let x = |end| Ok::<_, QueryError>(layout.caret(layout.step(at, end)?)?.x);
    Ok(x(Step::LineStart)? > x(Step::LineEnd)?)
}

impl Editor {
    /// Attach on demand. The first frame parses the text, later frames only
    /// convert the selection. A document too large for the renderer stays editable.
    pub fn frame(&mut self) -> Result<Frame<'_>, DocumentError> {
        if self.visual.is_none() {
            self.visual = Some(Box::new(State::new(&self.view, self.version)?));
        }
        let state = self.visual.as_ref().expect("attached above");
        Ok(Frame {
            document: &state.doc,
            selection: state.places(self.selection),
            pointer_down: state.drag.is_some(),
        })
    }

    /// Release the parsed document and stop forwarding edits. Recreate the
    /// panes on the next attachment, even if the text has not changed.
    pub fn detach_layout(&mut self) {
        self.visual = None;
    }

    /// Apply a syntax intent from the attached document as one command.
    /// Use [CaretTo::Carried] for tasks and delimiters and [CaretTo::Behind]
    /// for a list command at the caret. Layout changes alone do not invalidate
    /// a syntax plan. The caller can still inspect [Plan::skipped] afterwards.
    ///
    /// # Errors
    ///
    /// [VisualError::Stale] for another document, a detached document or
    /// an older text, before any timer runs. [VisualError::Input] if the
    /// entire edit cannot be accepted.
    pub fn apply_plan(
        &mut self,
        now: u64,
        plan: &Plan,
        caret: CaretTo,
    ) -> Result<Changes, VisualError> {
        let state = self.visual.as_ref().ok_or(Stale::Document)?;
        let edits = plan.edits(&state.doc)?;
        let bytes = edits
            .into_iter()
            .map(|edit| (Byte(edit.range.start)..Byte(edit.range.end), edit.text));
        Ok(self.apply_edits(now, bytes, caret)?)
    }

    pub(super) fn end_gesture(&mut self) {
        if let Some(state) = &mut self.visual {
            state.x = None;
            state.drag = None;
        }
    }

    /// How long others' changes wait, if the user holds the pointer down.
    pub(super) fn pointer_until(&self) -> Option<u64> {
        let state = self.visual.as_ref()?;
        state.drag.and(state.until)
    }

    /// Something begins to wait. A press that is over by now does not hold it.
    pub(super) fn forget_press(&mut self) {
        let holds = self.pointer_until().is_some_and(|until| until > self.now);
        if let Some(state) = &mut self.visual
            && !holds
        {
            state.until = None;
        }
    }

    pub(super) fn forget_affinity(&mut self) {
        if let Some(state) = &mut self.visual {
            state.sides = None;
        }
    }

    fn layout<'a>(
        &'a self,
        view: &'a View,
        stamp: &Stamp,
    ) -> Result<(&'a State, Layout<'a>, Places), Stale> {
        let state = self.visual.as_ref().ok_or(Stale::Document)?;
        Ok((
            state,
            view.layout(&state.doc, stamp)?,
            state.places(self.selection),
        ))
    }

    fn scalar(&self, place: Place) -> Result<Pos, QueryError> {
        self.view
            .pos_of(Byte(place.offset))
            .map_err(|_| QueryError::NoSuchPlace)
    }

    fn select_visual(
        &mut self,
        now: u64,
        selection: Selection,
        affinities: (Affinity, Affinity),
        x: Option<f32>,
        drag: Option<Drag>,
    ) {
        self.pass(now);
        let state = self
            .visual
            .as_mut()
            .expect("the checked layout stays attached during this call");
        let before = state.sides.unwrap_or_else(|| sides(self.selection));
        state.sides = Some(affinities);
        state.x = x;
        state.drag = drag;
        self.place_selection(selection, before.1 != affinities.1);
    }

    /// Move the head in the current layout. When extending, its anchor stays.
    /// Without extending, a step out of a selection goes to its edge.
    pub fn move_visual(
        &mut self,
        now: u64,
        view: &View,
        stamp: &Stamp,
        motion: Motion,
        extend: bool,
    ) -> Result<(), VisualError> {
        let (state, layout, selection) = self.layout(view, stamp)?;
        let from = selection.head;
        let mut x = None;
        let place = match motion {
            Motion::Word(direction) => {
                let last = state.search.as_ref().filter(|last| {
                    (&last.stamp, last.from, last.direction) == (stamp, from, direction)
                });
                let mut edge = last.and_then(|last| last.edge);
                match displayed_word(&layout, from, direction, &mut edge) {
                    Ok(place) => place,
                    Err(error) => {
                        let state = self.visual.as_mut().expect("it has a layout");
                        state.search = Some(Search {
                            stamp: stamp.clone(),
                            from,
                            direction,
                            edge,
                        });
                        return Err(error.into());
                    }
                }
            }
            // Out of a selection to its edge, as in `go`.
            Motion::Left | Motion::Right | Motion::Previous | Motion::Next
                if !extend && !self.selection.is_empty() =>
            {
                let first = match motion {
                    Motion::Previous => true,
                    Motion::Next => false,
                    _ => (motion == Motion::Left) != runs_left(&layout, from)?,
                };
                if (selection.anchor.offset < from.offset) == first {
                    selection.anchor
                } else {
                    from
                }
            }
            _ => {
                let step = match motion {
                    Motion::Left => Step::Left,
                    Motion::Right => Step::Right,
                    Motion::Previous => Step::Previous,
                    Motion::Next => Step::Next,
                    Motion::LineStart => Step::LineStart,
                    Motion::LineEnd => Step::LineEnd,
                    Motion::Up | Motion::Down => {
                        let wanted = match state.x {
                            Some(x) => x,
                            None => layout.caret(from)?.x,
                        };
                        x = Some(wanted);
                        if motion == Motion::Up {
                            Step::Up { x: wanted }
                        } else {
                            Step::Down { x: wanted }
                        }
                    }
                    Motion::Word(_) => unreachable!(),
                };
                let to = layout.step(from, step)?;
                // From hidden source the nearest stop can lie the other way.
                match motion {
                    Motion::Previous if to.offset > from.offset => from,
                    Motion::Next if to.offset < from.offset => from,
                    _ => to,
                }
            }
        };
        // The displayed string can have a stop *inside* a source cluster.
        // It is the source direction which matters, even on an RTL line.
        let at = self.scalar(place)?;
        let head = if at > self.selection.head {
            self.view.ceil_grapheme(at)
        } else {
            self.view.floor_grapheme(at)
        };
        let mut to = (head, place.affinity);
        if extend {
            let offset = self.view.byte_of(head).expect("a place in this text").0;
            let place = Place { offset, ..place };
            // The selection changes only by what is seen to change.
            if looks_the_same(&layout, place, from)? {
                to = (self.selection.head, from.affinity);
            } else if is_at_anchor(&layout, place, selection.anchor)? {
                to = (self.selection.anchor, selection.anchor.affinity);
            }
        }
        let (head, side) = to;
        let (anchor, a) = if extend {
            (self.selection.anchor, selection.anchor.affinity)
        } else {
            (head, side)
        };
        self.select_visual(now, Selection { anchor, head }, (a, side), x, None);
        Ok(())
    }

    /// Place or extend the selection at a point in the pane. A press holds
    /// reveal until release, and what others change too, but for 10 seconds at
    /// most, which another press does not begin again for what waits already. A
    /// new command or press interrupts an earlier drag.
    pub fn pointer(
        &mut self,
        now: u64,
        view: &View,
        stamp: &Stamp,
        point: Point,
        action: Pointer,
    ) -> Result<(), VisualError> {
        let (state, layout, selection) = self.layout(view, stamp)?;
        let hit = layout.hit(point).at;
        let at = self.scalar(hit)?;
        let word = || {
            let side = match hit.affinity {
                Before => Pos(at.0.saturating_sub(1)),
                After => at,
            };
            let range = self.view.segment_at(side);
            Selection {
                anchor: self.view.floor_grapheme(range.start),
                head: self.view.ceil_grapheme(range.end),
            }
        };
        let drag = match action {
            Pointer::Press | Pointer::Extend => Drag::Plain,
            Pointer::Word => Drag::Word(word()),
            Pointer::Drag => state.drag.ok_or(VisualError::NoPress)?,
        };
        let (to, affinities) = match drag {
            Drag::Plain => {
                let head = self.view.floor_grapheme(at);
                let anchor = self.selection.anchor;
                let side = selection.anchor.affinity;
                if action == Pointer::Press {
                    (Selection::caret(head), (hit.affinity, hit.affinity))
                } else if is_at_anchor(&layout, hit, selection.anchor)? {
                    (Selection::caret(anchor), (side, side))
                } else {
                    (Selection { anchor, head }, (side, hit.affinity))
                }
            }
            Drag::Word(start) => {
                let end = if action == Pointer::Word {
                    start
                } else {
                    word()
                };
                let to = if end.start() < start.start() {
                    Selection {
                        anchor: start.end(),
                        head: end.start(),
                    }
                } else {
                    Selection {
                        anchor: start.start(),
                        head: start.end().max(end.end()),
                    }
                };
                (to, sides(to))
            }
        };
        self.select_visual(now, to, affinities, None, Some(drag));
        // What has waited for one press does not wait longer for another one, also
        // if it waits for the edit in flight as well.
        let waits = self.head != self.revision;
        if action != Pointer::Drag
            && let Some(state) = &mut self.visual
            && !(waits && state.until.is_some())
        {
            state.until = Some(self.now.saturating_add(HOLD));
        }
        Ok(())
    }

    /// Release or cancel a drag even after a stale hit or a lost pointer.
    /// A subsequent update may reveal the selection. What others changed
    /// meanwhile shows in the next [`tick`](Self::tick), and
    /// [`next_call`](Self::next_call) asks for that at once.
    pub fn release_pointer(&mut self) {
        if let Some(state) = &mut self.visual {
            state.drag = None;
        }
    }

    /// Enter the source of a preceding displayed formula first (D66).
    /// Otherwise delete a selection or a preceding cluster as usual.
    pub fn backspace_visual(
        &mut self,
        now: u64,
        view: &View,
        stamp: &Stamp,
    ) -> Result<Changes, VisualError> {
        let (_, layout, selection) = self.layout(view, stamp)?;
        if self.selection.is_empty()
            && let Some(object) = layout.beside(selection.head, Before)?
            && object.kind == ObjectKind::Formula
        {
            let end = self
                .view
                .pos_of(Byte(object.range.end))
                .map_err(|_| QueryError::NoSuchPlace)?;
            self.select(now, Selection::caret(self.view.prev_grapheme(end)));
            return Ok(self.nothing());
        }
        Ok(self.erase(now, Unit::Cluster, Direction::Back)?)
    }
}

/// The last word step that missed a block. The host lays it out and asks again,
/// and what has been searched is not searched once more. Under one stamp a text
/// never changes, so this can stay after the answer.
struct Search {
    stamp: Stamp,
    from: Place,
    direction: Direction,
    /// The end of the last text that has no word on this side.
    edge: Option<Place>,
}

/// The start of the last displayed word before a place, or the end of the next
/// one after it. Without one it is the end of the text on that side. The search
/// begins behind `edge` if there is one, and moves it along.
///
/// The words are those of what the reader sees, by the rule of
/// [`Text::next_word_end`]. A passage ends at each hard end of a displayed line,
/// so a cell with a break in it has two. An object is a word too, but a task box
/// is none, as `[ ]` is none.
fn displayed_word(
    layout: &Layout<'_>,
    from: Place,
    direction: Direction,
    edge: &mut Option<Place>,
) -> Result<Place, QueryError> {
    let back = direction == Direction::Back;
    let to = loop {
        let (passage, at) = if let Some(edge) = *edge {
            let next = layout.step(edge, if back { Step::Previous } else { Step::Next })?;
            // At the end of the document there is no other text.
            if next.offset == edge.offset || (next.offset < edge.offset) != back {
                break edge;
            }
            let passage = layout.passage(next)?;
            // All of it is new, wherever the step came into it: a formula on its
            // own can meet the text beside it in one place, and is crossed whole.
            (passage, if back { passage.text.len() } else { 0 })
        } else {
            let passage = layout.passage(from)?;
            (passage, passage.at)
        };
        #[cfg(test)]
        tests::VISITS.with(|visits| visits.set(visits.get() + 1));
        let mut found = None;
        for (range, word) in segments(passage.text) {
            if back && range.start >= at {
                break;
            }
            if (back || range.end > at) && (word || has_object(layout, &passage, &range)?) {
                found = Some(range);
                if !back {
                    break;
                }
            }
        }
        if let Some(range) = found {
            let [start, end] = passage.places(range);
            break if back { start } else { end };
        }
        let end = if back { 0 } else { passage.text.len() };
        *edge = Some(passage.places(end..end)[0]);
    };
    // From inside of hidden source or an entity the edge can lie the other way.
    let wrong = if back {
        to.offset > from.offset
    } else {
        to.offset < from.offset
    };
    Ok(if wrong { from } else { to })
}

/// Whether a segment has an object that counts as a word. Its last character is
/// U+FFFC, or U+2069 behind the text in place of an image. The source can have
/// both itself, and then there is no object.
fn has_object(
    layout: &Layout<'_>,
    passage: &Passage<'_>,
    segment: &Range<usize>,
) -> Result<bool, QueryError> {
    let last = ['\u{fffc}', '\u{2069}'];
    for (at, last) in passage.text[segment.clone()].match_indices(last) {
        let at = segment.start + at;
        let [_, end] = passage.places(at..at + last.len());
        let beside = layout.beside(end, Before)?;
        if beside.is_some_and(|o| !matches!(o.kind, ObjectKind::TaskBox { .. })) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether a caret for one place looks like the one for the other: at the same
/// stop, and drawn there on the same side of a wrap or of a change of direction.
/// No two texts end in one place, since a step from there leads further on in the
/// source. What they show says nothing: a blank line shows as little as the next.
fn looks_the_same(layout: &Layout<'_>, one: Place, other: Place) -> Result<bool, QueryError> {
    let stop = |place| {
        let passage = layout.passage(place)?;
        let end = passage.text.len();
        let caret = layout.caret(place)?;
        Ok((passage.places(end..end)[1], passage.at, caret.rect))
    };
    Ok(stop(one)? == stop(other)?)
}

/// Whether a head there would select nothing that is seen. If the anchor is not
/// laid out, it is somewhere else.
fn is_at_anchor(layout: &Layout<'_>, head: Place, anchor: Place) -> Result<bool, QueryError> {
    match looks_the_same(layout, head, anchor) {
        Err(QueryError::NotLaidOut(_)) => Ok(false),
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Name, NameRun, Names, Revision, RunId, Start, pane::Pane};
    use std::cell::Cell;

    thread_local! {
        /// How many texts the word steps of this thread have looked through.
        pub static VISITS: Cell<usize> = const { Cell::new(0) };
    }

    fn open(source: &str) -> Editor {
        let text = Text::try_from(source).unwrap();
        let name = Name {
            run: RunId([1; 32]),
            offset: 0,
        };
        let names = Names::new([NameRun::new(name, text.len()).unwrap()]).unwrap();
        Editor::open(Start::new(Revision(0), text, names), 0).unwrap()
    }

    /// Presses a key once. If it misses a block, that is laid out for the next
    /// time.
    fn is_done(
        editor: &mut Editor,
        pane: &mut Pane,
        stamp: &Stamp,
        direction: Direction,
        extend: bool,
    ) -> bool {
        let key = Motion::Word(direction);
        let need = match editor.move_visual(0, &pane.view, stamp, key, extend) {
            Ok(()) => return true,
            Err(VisualError::Query(QueryError::NotLaidOut(need))) => need,
            Err(error) => panic!("{error:?}"),
        };
        let document = editor.frame().unwrap().document;
        let resources = &mut pane.resources;
        pane.view.prepare(document, resources, &need).unwrap();
        false
    }

    /// Hundreds of paragraphs without a word lie beyond the screen. Each of them
    /// stops the key once, until the host has laid it out. All presses together
    /// look at each paragraph once.
    #[test]
    fn a_word_step_that_waits_for_a_layout_goes_on_where_it_was() {
        let count = 300;
        let mut editor = open(&format!("a\n\n{}b", "!\n\n".repeat(count)));
        let end = editor.view().end();
        for (from, direction, to, extend) in [
            (Pos(1), Direction::Forward, end, false),
            (Pos(1), Direction::Forward, end, true),
            (Pos(end.0 - 1), Direction::Back, Pos(0), false),
            (Pos(end.0 - 1), Direction::Back, Pos(0), true),
        ] {
            let mut pane = Pane::new(&mut editor, deve_render::Mode::Preview);
            editor.select(0, Selection::caret(from));
            let stamp = pane.update(&mut editor);
            VISITS.set(0);
            let mut waits = 0;
            while !is_done(&mut editor, &mut pane, &stamp, direction, extend) {
                waits += 1;
            }
            assert_eq!(editor.selection().head, to, "{direction:?}");
            assert!(waits > count - 50, "{direction:?}: {waits}");
            assert_eq!(VISITS.get(), count + 2, "{direction:?}");
        }
    }

    /// Only the same key at the same place of the same layout goes on. Each other
    /// one begins at the head.
    #[test]
    fn another_word_step_does_not_go_on_where_the_last_one_was() {
        let source = format!("a b\n\n{}c", "!\n\n".repeat(300));
        for (direction, head, insert, to) in [
            (Direction::Back, Pos(3), "", Pos(2)),
            (Direction::Forward, Pos(0), "", Pos(1)),
            (Direction::Forward, Pos(3), " d", Pos(5)),
        ] {
            let mut editor = open(&source);
            let mut pane = Pane::new(&mut editor, deve_render::Mode::Preview);
            editor.select(0, Selection::caret(Pos(3)));
            let mut stamp = pane.update(&mut editor);
            let on = Direction::Forward;
            for _ in 0..50 {
                assert!(!is_done(&mut editor, &mut pane, &stamp, on, false));
            }
            if !insert.is_empty() {
                editor.insert(0, insert).unwrap();
            }
            editor.select(0, Selection::caret(head));
            if !insert.is_empty() {
                stamp = pane.update(&mut editor);
            }
            VISITS.set(0);
            while !is_done(&mut editor, &mut pane, &stamp, direction, false) {}
            assert_eq!(editor.selection(), Selection::caret(to), "{direction:?}");
            assert_eq!(VISITS.get(), 1, "{direction:?} from {head:?}");
        }
    }
}
