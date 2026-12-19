//! The single-writer repository engine and its fixed-cut views.

mod cache;
mod command;
#[cfg(feature = "testkit")]
pub mod diff;
#[cfg(not(feature = "testkit"))]
#[expect(dead_code, reason = "wired into doc.edit in P5-6 step 3")]
mod diff;
mod engine;
mod events;
mod read;
mod rope;
mod version;

pub use cache::ViewWork;
pub use command::{
    CommandAnswer, CommandError, DeviceSignError, DeviceSigner, FieldError, Session,
};
pub use engine::{Engine, RepoStatus};
pub use events::{CommitEvent, Subscription, TextChange, TreeChange, ViewChanges, ViewDelta};
pub use read::{
    AliasCursor, AmbiguousPath, AnchorRow, DocumentPage, GrantRow, HistoryFilter, HistoryFragment,
    HistoryPosition, Inclusion, InclusionState, Node, Page, PageCursor, ReadError, Scope,
    SnapshotPage, SnapshotPosition, TextRun,
};
pub use version::{At, Projection};
