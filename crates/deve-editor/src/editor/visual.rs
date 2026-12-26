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

/// What an editor lends a pane for an update. Multiple panes share a document.
pub struct Frame<'a> {
    /// Pass this to the pane's view.
    pub document: &'a Document,
    /// In bytes of this document revision, with affinities.
    pub selection: Places,
    /// Pass this to the pane being dragged to hold its revealed ranges.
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
            Motion::Word(direction) => displayed_word(&layout, from, direction)?,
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
        let (anchor, a) = if extend {
            (self.selection.anchor, selection.anchor.affinity)
        } else {
            (head, place.affinity)
        };
        self.select_visual(
            now,
            Selection { anchor, head },
            (a, place.affinity),
            x,
            None,
        );
        Ok(())
    }

    /// Place or extend the selection at a point in the pane. A press holds
    /// reveal until release. A new command or press interrupts an earlier drag.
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
                if action == Pointer::Press {
                    (Selection::caret(head), (hit.affinity, hit.affinity))
                } else {
                    (
                        Selection {
                            anchor: self.selection.anchor,
                            head,
                        },
                        (selection.anchor.affinity, hit.affinity),
                    )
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
        Ok(())
    }

    /// Release or cancel a drag even after a stale hit or a lost pointer.
    /// A subsequent update may reveal the selection.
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

/// The start of the last displayed word before a place, or the end of the next
/// one after it. Without one it is the end of the text on that side.
///
/// The words are those of what the reader sees, by the rule of
/// [`Text::next_word_end`]. A passage ends at each hard end of a displayed line,
/// so a cell with a break in it has two. An object is a word too, but a task box
/// is none, as `[ ]` is none.
fn displayed_word(
    layout: &Layout<'_>,
    from: Place,
    direction: Direction,
) -> Result<Place, QueryError> {
    let back = direction == Direction::Back;
    let mut place = from;
    let to = loop {
        let passage = layout.passage(place)?;
        let mut found = None;
        for (range, word) in segments(passage.text) {
            if back && range.start >= passage.at {
                break;
            }
            if (back || range.end > passage.at) && (word || has_object(layout, &passage, &range)?) {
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
        // On to the near edge of the next text. At the end of the document there
        // is none.
        let edge = if back { 0 } else { passage.text.len() };
        let [edge, _] = passage.places(edge..edge);
        let next = layout.step(edge, if back { Step::Previous } else { Step::Next })?;
        if next.offset == edge.offset || (next.offset < edge.offset) != back {
            break edge;
        }
        place = next;
    };
    // From inside of hidden source or an entity the edge can lie the other way.
    let wrong = if back {
        to.offset > from.offset
    } else {
        to.offset < from.offset
    };
    Ok(if wrong { from } else { to })
}

/// Whether a segment has an object that counts as a word. The text itself can
/// have the character that stands for one, and that is no object.
fn has_object(
    layout: &Layout<'_>,
    passage: &Passage<'_>,
    segment: &Range<usize>,
) -> Result<bool, QueryError> {
    for (at, object) in passage.text[segment.clone()].match_indices('\u{fffc}') {
        let at = segment.start + at;
        let [_, end] = passage.places(at..at + object.len());
        let beside = layout.beside(end, Before)?;
        if beside.is_some_and(|o| !matches!(o.kind, ObjectKind::TaskBox { .. })) {
            return Ok(true);
        }
    }
    Ok(false)
}
