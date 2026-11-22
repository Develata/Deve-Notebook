//! Errors shared by every replica implementation.

use deve_model::{NodeId, OpId};

/// Why an event could not be applied. Applying an event that fails leaves
/// the replica unchanged.
#[derive(Clone, PartialEq, Eq, Debug, thiserror::Error)]
pub enum ReplayError {
    /// The event was already applied.
    #[error("event {0:?} was already applied")]
    DuplicateEvent(OpId),
    /// A parent of the event has not been applied (causal delivery is the
    /// caller's job; the ledger parks such events).
    #[error("event {event:?} names parent {parent:?}, which has not been applied")]
    MissingParent {
        /// The rejected event.
        event: OpId,
        /// The first missing parent, in ascending ID order.
        parent: OpId,
    },
    /// A position or range lies outside the visible text of the event's
    /// parent version.
    #[error(
        "event {event:?}: position {pos} with length {len} exceeds the {visible} visible characters of its parent version"
    )]
    OutOfRange {
        /// The rejected event.
        event: OpId,
        /// The requested position.
        pos: u32,
        /// The requested length (0 for an insert).
        len: u32,
        /// Visible characters in the parent version.
        visible: u32,
    },
    /// An insert of more than `u32::MAX` characters: character offsets in
    /// [`deve_model::CharId`] are `u32`.
    #[error("event {0:?} inserts more than u32::MAX characters")]
    InsertTooLong(OpId),
    /// An insert with empty text, or a delete of zero characters.
    #[error("event {0:?} inserts no text or deletes no characters")]
    EmptyOperation(OpId),
    /// A move names a reserved node as the node to move.
    #[error("event {event:?} tries to move the reserved node {node:?}")]
    ReservedNode {
        /// The rejected event.
        event: OpId,
        /// The reserved node.
        node: NodeId,
    },
    /// The given events contain a cycle, so they have no causal order.
    #[error("the events contain a cycle")]
    Cycle,
    /// The replica cannot hold the event: it would reach `u32::MAX` events,
    /// inserted characters or parent links in one document. This is a limit
    /// of the replica, not a validity rule, so the ledger must not treat it
    /// as a rejection of the op. It is checked after every validity error.
    #[error("event {0:?} exceeds the replica's u32 capacity for one document")]
    CapacityExceeded(OpId),
}
