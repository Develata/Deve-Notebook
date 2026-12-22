//! Text replay: turn a set of [`TextEvent`]s into the visible character
//! sequence of one document.
//!
//! Two implementations follow the same semantics
//! (`docs/work/1a-semantics.md`): [`ReferenceText`], a direct FugueMax
//! interpreter that favours obviousness over speed, and [`EgWalkerText`],
//! the optimized Eg-walker replay. Tests drive both through
//! [`TextReplica`] and require identical output.

mod egwalker;
mod reference;

pub use egwalker::{DiffRun, EgWalkerStats, EgWalkerText, FullOrder, SlotRun};
pub use reference::ReferenceText;

use crate::{ReplayError, causal_order};
use deve_model::{ActorId, CharId, OpId, TextEvent};

/// One visible character of a materialized document: the compared output of
/// the Phase 1a main gate.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct VisibleChar {
    /// The character's identity.
    pub id: CharId,
    /// The character.
    pub value: char,
    /// The author of the op that inserted it.
    pub author: ActorId,
}

/// One edit of the visible document, reported by
/// [`EgWalkerText::apply_reporting`] (Phase 1b, B6.7, D41).
///
/// **Sequential positions.** A list of changes is applied in order, each at
/// positions in the sequence as it stands after the changes before it (not
/// as it was before the first). So applying the list reported by one call
/// to `visible()` as it was before that call gives `visible()` after it,
/// character IDs and authors included.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum VisibleChange {
    /// `chars` now occupy positions `pos .. pos + chars.len()`; the
    /// characters from `pos` on before the change follow them.
    Insert {
        /// Where the first inserted character now is.
        pos: u32,
        /// The inserted characters, in document order; never empty.
        chars: Vec<VisibleChar>,
    },
    /// The `len` characters at positions `pos .. pos + len` are gone.
    Delete {
        /// The first removed position.
        pos: u32,
        /// How many characters were removed; never 0.
        len: u32,
    },
}

/// Consumes visible edits in the sequential positions of [`VisibleChange`].
/// Lengths and offsets count Unicode scalar values.
pub trait ChangeSink {
    /// Inserts `len` characters from `op`, starting at its `offset`, at `pos`.
    fn insert(&mut self, pos: u32, op: OpId, offset: u32, len: u32);

    /// Removes the `len` characters starting at `pos`.
    fn delete(&mut self, pos: u32, len: u32);
}

/// A text replica that accepts events in any causal order.
///
/// `Default` builds the empty document, so generic tests can make fresh
/// replicas. A trait (not an enum) keeps the two implementations in separate
/// files with no shared state.
pub trait TextReplica: Default {
    /// Applies one event.
    ///
    /// Precondition: every op in `event.text_parents` has been applied
    /// (`auth_deps` are ignored). Postcondition on `Ok`: the event is part of
    /// the replica's version. On `Err` the replica is unchanged.
    fn apply(&mut self, event: &TextEvent) -> Result<(), ReplayError>;

    /// The visible characters of the current version, in document order.
    fn visible(&self) -> Vec<VisibleChar>;

    /// Every undone insert or delete, ascending by op ID (undo spec U9).
    fn undone(&self) -> Vec<crate::UndoneOp>;

    /// Every applied control op, ascending by op ID (undo spec U9).
    fn control(&self) -> Vec<crate::ControlState>;
}

/// Builds a replica from an unordered event set by applying the events in
/// [`causal_order`].
pub fn replay<R: TextReplica>(events: &[TextEvent]) -> Result<R, ReplayError> {
    let mut replica = R::default();
    for event in causal_order(events)? {
        replica.apply(event)?;
    }
    Ok(replica)
}

/// The visible text as a `String`, for assertions and debugging.
pub fn to_string(chars: &[VisibleChar]) -> String {
    chars.iter().map(|c| c.value).collect()
}
