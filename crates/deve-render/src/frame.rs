//! What goes into an update of a view, and what comes out of it.

use std::{ops::Range, sync::Arc};

use crate::{
    changes::Pos,
    document::{DocumentId, TextRevision},
    externals::ExternalId,
    geometry::{Delta, Point, Size},
    settings::Settings,
};

/// Tells one view from every other one.
// The address of an allocation that every copy keeps alive.
#[derive(Clone, Debug)]
pub(crate) struct ViewId(pub Arc<()>);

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
    pub(crate) document: DocumentId,
    pub(crate) revision: TextRevision,
    pub(crate) view: ViewId,
    pub(crate) generation: u64,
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
    /// [`View::follow`](crate::View::follow).
    #[error("the view has no layout")]
    NoLayout,
    /// The text is another one. Offsets go through [`Document::map`](crate::Document::map).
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
    /// A page was requested in scrolling text.
    #[error("there are no pages in this flow")]
    NoPages,
    /// A range of [`Input::reveal`] ends before it begins.
    #[error("the range {index} to reveal ends before it begins")]
    Backwards {
        /// Its place in the list.
        index: usize,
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
    /// To the line in which the caret of a place stands.
    To {
        /// The place.
        at: Pos,
        /// Where its line goes.
        align: Align,
    },
    /// What is under this point stays there, for a zoom.
    Around(Point),
    /// To a page, starting at zero. [`ScrollState::jump`] reports progress.
    Page(u32),
}

/// A time in milliseconds. It counts from anywhere, and is only compared with
/// others of the same clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Millis(pub u64);

/// All that a view depends on beside the document and the resources.
#[derive(Clone, Copy, Debug)]
pub struct Input<'a> {
    /// For previews, which are not drawn anew for each letter that is typed.
    pub now: Millis,
    /// The text that the offsets below are of.
    pub revision: TextRevision,
    /// Compared with those of the last update.
    pub settings: &'a Settings,
    /// Its size in logical units.
    pub viewport: Size,
    /// Applied once.
    pub scroll: Scroll,
    /// The first one is the main one. What they touch is shown as source, in
    /// [`Mode::Live`](crate::Mode::Live).
    pub selections: &'a [Selection],
    /// Whether a button is held that was pressed on the text. From the first such
    /// update to the first one without, nothing on screen moves but by scrolling:
    /// the selections reveal nothing, images keep their sizes and equations their
    /// numbers.
    pub pointer_down: bool,
    /// Ranges of the text that are shown as source too, as if they were selected.
    pub reveal: &'a [Range<usize>],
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
    /// The count or its estimate, in paged text.
    pub pages: Option<crate::Pages>,
    /// A jump, until the next movement. While the pointer is down none is pending.
    pub jump: Option<crate::Jump>,
    /// The size of all that can be scrolled to.
    pub content: Size,
    /// The upper left corner of the viewport in it.
    pub offset: Point,
    /// Whether no height is an estimate any more, no image or diagram waits for its
    /// size, and every equation number is in its place.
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
    /// When to update again, also if nothing happens until then: a preview waits
    /// for its next turn.
    pub next_update: Option<Millis>,
    /// How many blocks have a height that is an estimate, and that
    /// [`crate::View::advance`] has not laid out yet.
    pub remaining: usize,
    /// How many formulas are not read yet for their equation numbers. While there
    /// are any, some numbers and references are empty.
    pub unread: usize,
    /// The images and diagrams that a view of this document shows and that nobody
    /// has begun to load, those on screen first.
    pub wanted: Vec<ExternalId>,
}

/// What [`View::advance`](crate::View::advance) has left. If that is nothing, the next update of the same
/// text in the same settings and width is exact, but for images and diagrams without a
/// size. While the pointer is down what was found waits for the release. Numbers that
/// were read meanwhile can then leave more to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Progress {
    /// How many blocks have a height that is an estimate, as far as it is known.
    /// It can grow when the last formula is read.
    pub remaining: usize,
    /// How many formulas are not read yet for their equation numbers.
    pub unread: usize,
    /// As in [`Report::wanted`].
    pub wanted: Vec<ExternalId>,
}
