//! A command describes an action on IDs, including the destination.
//! No path or unconfirmed ID can become part of the request.
use deve_editor::Code;
use deve_model::{
    ActorId, BranchId, NodeId, NodeKind, RepoId, SignerKey,
    request::{Command, CommandBase},
    wire::{Bytes, Digest, RequestId},
};

/// An action on the tree version last taken from the handle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeCommand {
    /// Create a document or directory under an existing parent.
    Create {
        /// Chosen directory.
        parent: NodeId,
        /// Document or directory.
        kind: NodeKind,
        /// Exact UTF-8 name.
        name: String,
    },
    /// Change only the name.
    Rename {
        /// Existing node.
        node: NodeId,
        /// New UTF-8 name.
        name: String,
    },
    /// Change the parent. Moving to TRASH has the checks of delete.
    Move {
        /// Existing node.
        node: NodeId,
        /// New parent.
        dst: NodeId,
    },
    /// Move into trash.
    Delete {
        /// Existing node.
        node: NodeId,
    },
    /// Move out of trash to the chosen parent.
    Restore {
        /// Node to restore.
        node: NodeId,
        /// New parent.
        dst: NodeId,
    },
}

impl TreeCommand {
    /// A creation has no row to lock until its receipt names a node.
    pub fn target(&self) -> Option<NodeId> {
        match *self {
            Self::Create { .. } => None,
            Self::Rename { node, .. }
            | Self::Move { node, .. }
            | Self::Delete { node }
            | Self::Restore { node, .. } => Some(node),
        }
    }

    pub(crate) fn wire(&self, base: CommandBase) -> Command<'_> {
        match self {
            Self::Create {
                parent,
                kind: NodeKind::Doc,
                name,
            } => Command::DocCreate {
                base,
                parent: *parent,
                name,
            },
            Self::Create {
                parent,
                kind: NodeKind::Dir,
                name,
            } => Command::DirCreate {
                base,
                parent: *parent,
                name,
            },
            Self::Rename { node, name } => Command::TreeRename {
                base,
                node: *node,
                name,
            },
            Self::Move { node, dst } => Command::TreeMove {
                base,
                node: *node,
                dst: *dst,
            },
            Self::Delete { node } => Command::TreeDelete { base, node: *node },
            Self::Restore { node, dst } => Command::TreeRestore {
                base,
                node: *node,
                dst: *dst,
            },
        }
    }

    pub(crate) fn read(c: Command<'_>) -> Option<(BranchId, Self)> {
        use Command::*;
        c.fields(false).ok()?;
        Some(match c {
            DocCreate { base, parent, name } => (
                base.branch,
                Self::Create {
                    kind: NodeKind::Doc,
                    parent,
                    name: name.into(),
                },
            ),
            DirCreate { base, parent, name } => (
                base.branch,
                Self::Create {
                    kind: NodeKind::Dir,
                    parent,
                    name: name.into(),
                },
            ),
            TreeRename { base, node, name } => (
                base.branch,
                Self::Rename {
                    node,
                    name: name.into(),
                },
            ),
            TreeMove { base, node, dst } => (base.branch, Self::Move { node, dst }),
            TreeDelete { base, node } => (base.branch, Self::Delete { node }),
            TreeRestore { base, node, dst } => (base.branch, Self::Restore { node, dst }),
            _ => return None,
        })
    }
}

/// Durable state, also available offline. A receipt describes the
/// original action, even when its effect has since been undone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeState {
    /// Awaiting settlement. A reconnect starts with request.status.
    Open,
    /// No more sends. Awaiting the last status on a new connection.
    Abandoned,
    /// A committed action, including a change already achieved.
    Done(NodeId),
    /// The rejected record is durable, including on RequestConflict.
    Refused(Code),
    /// The store or key changed. This may already be in the tree.
    Unknown,
    /// As far as Deve knows only. A queued request can still take effect.
    NotCarriedOut,
    /// The unknown outcome was shown. S2 still retains its material.
    ShownUnknown,
    /// Unusable evidence or a persistent local error. No automatic resend.
    Held(Code),
}

impl TreeState {
    /// This result should be shown and acknowledged.
    pub fn is_end(&self) -> bool {
        matches!(
            self,
            Self::Done(_) | Self::Refused(_) | Self::Unknown | Self::NotCarriedOut
        )
    }
}

/// The small part of a command kept between attempts. Canonical bytes,
/// including all heads, live in its private file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeEntry {
    /// Fresh identity of the action, stable across restarts.
    pub id: RequestId,
    /// Repository in which the action was given.
    pub repo: RepoId,
    /// Raw instance bytes supplied at connection time.
    pub store: Bytes,
    /// Original host key.
    pub key: SignerKey,
    /// Session author when the request was made.
    pub author: ActorId,
    /// Target branch.
    pub branch: BranchId,
    /// Action with its original arguments.
    pub command: TreeCommand,
    /// Last published state.
    pub state: TreeState,
    pub(crate) seq: u64,
    pub(crate) digest: Digest,
    pub(crate) size: usize,
}

/// A fresh hello and an absent receipt are different evidence. In
/// particular an abandoned request gets one question, never another send.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Route {
    Status,
    Send,
    End(TreeState),
}

impl TreeEntry {
    pub(crate) fn route(&self, key: SignerKey, store: &Bytes, previous: bool) -> Option<Route> {
        use TreeState::*;
        match self.state {
            Open | Abandoned | Held(_) if self.store != *store || self.key != key => {
                Some(Route::End(Unknown))
            }
            Open | Abandoned if previous => Some(Route::Status),
            Open => Some(Route::Send),
            _ => None,
        }
    }

    pub(crate) fn absent(&self) -> Route {
        match self.state {
            TreeState::Abandoned => Route::End(TreeState::NotCarriedOut),
            TreeState::Open => Route::Send,
            _ => unreachable!("only a pending question"),
        }
    }
}
