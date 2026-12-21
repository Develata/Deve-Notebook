//! The single-writer repository engine and its fixed-cut views.

mod cache;
mod command;
#[cfg(feature = "testkit")]
pub mod diff;
#[cfg(not(feature = "testkit"))]
mod diff;
mod engine;
mod events;
mod read;
mod rope;
mod version;
mod wide;

pub use cache::ViewWork;
#[cfg(feature = "testkit")]
pub use cache::{CacheCharge, CacheCharges};
pub use command::{
    CommandAnswer, CommandError, DeviceSignError, DeviceSigner, FieldError, Session,
};
#[cfg(feature = "testkit")]
pub use deve_ledger::store::{
    HookCounts, Point, take_hook_counts, with_hook_counts, with_point_observer,
};
pub use engine::{Engine, RepoStatus};
pub use events::{CommitEvent, Subscription, TextChange, TreeChange, ViewChanges, ViewDelta};
pub use read::{
    AliasCursor, AmbiguousPath, AnchorRow, DocumentPage, GrantRow, HistoryFilter, HistoryFragment,
    HistoryPosition, Inclusion, InclusionState, Node, Page, PageCursor, ReadError, Scope,
    SnapshotPage, SnapshotPosition, TextRun,
};
pub use version::{At, Projection};
pub use wide::{WidePage, WidePart, WidePosition, WideScope};
