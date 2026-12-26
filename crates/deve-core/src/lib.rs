//! The single-writer repository engine and its fixed-cut views.

/// The lib tests' counting allocator: one in the whole test binary.
#[cfg(all(test, feature = "testkit"))]
#[path = "../../deve-ledger/tests/common/allocations.rs"]
mod allocations;
mod cache;
mod command;
/// The ledger tests' fixture world, for the lib tests that need a real store.
#[cfg(test)]
#[path = "../../deve-ledger/tests/common/mod.rs"]
mod common;
#[cfg(feature = "testkit")]
pub mod diff;
#[cfg(not(feature = "testkit"))]
mod diff;
mod engine;
mod events;
// Only tests reach this module until the engine jobs are connected in M1.
#[allow(dead_code)]
mod folder;
#[cfg(test)]
mod folder_oracle;
mod read;
mod rope;
mod stream;
#[cfg(test)]
#[path = "../../deve-ledger/tests/support/mod.rs"]
mod support;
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
#[cfg(feature = "testkit")]
pub use events::Subscription;
pub use events::{CommitEvent, TextChange, TreeChange, ViewChanges, ViewDelta};
pub use read::{
    AliasCursor, AliasFragment, AliasPosition, AliasStart, AliasWirePage, AmbiguousPath, AnchorRow,
    DocumentPage, GrantFragment, GrantRow, HistoryFilter, HistoryFragment, HistoryPosition,
    Inclusion, InclusionState, Node, OpPosition, Page, PageCursor, ReadError, Resolution,
    ResolvePosition, Scope, SnapshotPage, SnapshotPosition, Start, TextRun, TreePosition, WirePage,
    check_components,
};
pub use stream::{StreamChange, StreamLimit, StreamOffset, StreamStep, Taken};
#[cfg(feature = "testkit")]
pub use version::test_history_rows;
pub use version::{At, Projection};
pub use wide::{ViewScope, WidePage, WidePart, WidePosition, WideScope};
