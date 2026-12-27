//! Command preparation at the writer cut. No signature is requested here.

mod alias;
mod anchor;
mod auth;
pub(crate) use auth::folder_author;
mod base;
mod control;
mod document;
mod edit;
pub(crate) use edit::{Save as FolderSave, folder_overlaps};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) mod folder;
mod graph;
mod tree;

use crate::cache::{Loads, Views};
pub use deve_ledger::store::DeviceSignError;
use deve_ledger::store::codec::Detail;
use deve_ledger::store::{
    CommandCut, CommandSettlement, FramePlan, Prepared, Result, StoreError, TextView, TreeView,
};
use deve_model::code::Code;
pub use deve_model::request::FieldError;
use deve_model::request::{Command, CommandBase, EditInput};
use deve_model::{
    ActorId, BranchId, DocId, Frontier, NodeId, NodeKind, NodeRef, Op, OpId, Payload, RepoId,
    SignerKey, Target,
};
#[cfg(feature = "testkit")]
pub(crate) use edit::{NORMALIZED, Normalized, arm_splices, clear_splices};
use std::borrow::Cow;

/// The device adds the op signature domain tag to the bare canonical body.
pub trait DeviceSigner {
    /// Key whose grants and session binding the host uses.
    fn public_key(&self) -> SignerKey;
    /// Sign one bare body, adding the domain tag exactly once.
    fn sign_op_body(&self, body: &[u8]) -> std::result::Result<[u8; 64], DeviceSignError>;
}

/// One connection's binding to a key and, for the host's own key, to its
/// author. [`crate::Engine::open_session`] is the only way to make one, so a
/// host cannot name an author. The author is read once, at open, and stays
/// for the session's lifetime (S2 §1.2); grants are judged at each command's
/// cut. It borrows nothing from the engine, and is meaningful only for the
/// engine that opened it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Session {
    pub(crate) key: SignerKey,
    pub(crate) author: Option<ActorId>,
}

impl Session {
    /// The bound key: the creating key of every write in this session.
    pub fn key(&self) -> SignerKey {
        self.key
    }

    /// The bound author. None for another key than the host's, and when the
    /// host key's unrevoked grants had no default author at open (see
    /// `deve_ledger::store::identity::AuthorRead`).
    pub fn author(&self) -> Option<ActorId> {
        self.author
    }
}

/// A caller or writer error outside the settlement protocol.
#[derive(Debug, thiserror::Error)]
pub enum CommandError {
    /// A signed entry belongs on the entry path.
    #[error("expected a command, got a signed entry")]
    SignedEntry,
    /// The builder broke an invariant of its own. Nothing was recorded, the
    /// store is intact and the writer keeps running.
    #[error("command builder defect: {0}")]
    BuilderDefect(&'static str),
    /// Original writer failure.
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// The typed answer for the protocol adapter.
#[derive(Debug, Eq, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "One inline settlement per command"
)]
pub enum CommandAnswer {
    /// A malformed argument, never recorded.
    FieldError(FieldError),
    /// The writer's answer, including unrecorded session or clock errors.
    Settled(CommandSettlement),
}

pub(crate) enum Builder<'a> {
    Edit {
        doc: DocId,
        base: &'a CommandBase,
        merge: bool,
        input: &'a EditInput<'a>,
    },
    Tree(&'a CommandBase, tree::Action<'a>),
    Control(&'a CommandBase, control::Action<'a>),
    Anchor(&'a CommandBase, &'a str, &'a str),
    Alias {
        name: &'a str,
        expected: Option<BranchId>,
        to: Option<BranchId>,
    },
}

#[derive(Clone, Copy)]
pub(crate) struct EditLimits {
    pub(crate) diff: Option<crate::diff::DiffLimits>,
    pub(crate) body: usize,
    /// Coverage probes before a control walks its base's history.
    pub(crate) probes: usize,
}

impl Default for EditLimits {
    fn default() -> Self {
        Self {
            diff: Some(crate::diff::DiffLimits::V1),
            body: deve_ledger::MAX_BODY_LEN,
            probes: base::PROBES,
        }
    }
}

/// One command as the engine received it.
pub(crate) struct Call<'a> {
    pub(crate) limits: EditLimits,
    #[cfg(feature = "testkit")]
    pub(crate) fail_next_diff_check: &'a mut bool,
    pub(crate) session: Session,
    /// The request's author, equal to the session's once row 5 has passed.
    pub(crate) author: ActorId,
    pub(crate) repo: RepoId,
    pub(crate) now: Option<u64>,
    pub(crate) signer: &'a dyn DeviceSigner,
}

impl<'a> Builder<'a> {
    pub(crate) fn for_method(method: &'a Command<'_>) -> Self {
        use Command::*;
        use tree::Action::*;
        match *method {
            DocEdit {
                doc,
                ref base,
                merge,
                ref input,
            } => Self::Edit {
                doc,
                base,
                merge,
                input,
            },
            DocCreate {
                ref base,
                parent,
                name,
            } => Self::Tree(base, Create(parent, name, NodeKind::Doc)),
            DirCreate {
                ref base,
                parent,
                name,
            } => Self::Tree(base, Create(parent, name, NodeKind::Dir)),
            TreeRename {
                ref base,
                node,
                name,
            } => Self::Tree(base, Rename(node, name)),
            TreeMove {
                ref base,
                node,
                dst: NodeId::TRASH,
            }
            | TreeDelete { ref base, node } => Self::Tree(base, Delete(node)),
            TreeMove {
                ref base,
                node,
                dst,
            } => Self::Tree(base, Move(node, dst)),
            TreeRestore {
                ref base,
                node,
                dst,
            } => Self::Tree(base, Restore(node, dst)),
            AnchorCreate {
                ref base,
                name,
                message,
            } => Self::Anchor(base, name, message),
            BranchAliasPut {
                name, expected, to, ..
            } => Self::Alias {
                name,
                expected,
                to: Some(to),
            },
            BranchAliasRemove { name, expected, .. } => Self::Alias {
                name,
                expected: Some(expected),
                to: None,
            },
            UndoIntent {
                ref base,
                target_author,
                target_intent,
            } => Self::Control(
                base,
                control::Action::Undo(deve_model::IntentKey {
                    author: target_author,
                    intent: target_intent,
                }),
            ),
            RedoOps {
                ref base,
                ref targets,
            } => Self::Control(base, control::Action::Redo(targets)),
        }
    }

    pub(crate) fn prepare(
        self,
        cut: &CommandCut<'_>,
        views: &Views,
        loads: &Loads,
        call: Call<'a>,
        defect: &mut Option<crate::diff::DiffDefect>,
    ) -> Result<Decision<'a>> {
        if call.session.key != call.signer.public_key() {
            return Ok(Prepared::Unrecorded(Code::CommandNeedsHostSession));
        }
        if call.session.author != Some(call.author) {
            return Ok(Prepared::Unrecorded(Code::AuthorNotBound));
        }
        let context = Context {
            cut,
            views,
            loads,
            call,
        };
        if let Self::Edit { base, .. }
        | Self::Tree(base, _)
        | Self::Control(base, _)
        | Self::Anchor(base, ..) = self
            && !base::contained(cut, base)?
        {
            return Ok(refuse(Code::UnknownBase, Detail::None));
        }
        match self {
            Self::Edit {
                doc,
                base,
                merge,
                input,
            } => context.edit(doc, base, merge, input, defect),
            Self::Control(base, action) => context.control(base, action),
            Self::Tree(base, action) => context.tree(base, action),
            Self::Anchor(base, name, message) => context.anchor(base, name, message),
            Self::Alias { name, expected, to } => context.alias(name, expected, to),
        }
    }
}

/// The inputs a command and an intake have in common once their
/// separate authorization checks at the writer cut have succeeded.
#[derive(Clone, Copy)]
pub(crate) struct Signing<'a> {
    pub repo: RepoId,
    pub key: SignerKey,
    pub signer: &'a dyn DeviceSigner,
    pub author: ActorId,
    pub grant: OpId,
    pub branch: BranchId,
    pub intent: deve_model::IntentId,
}

impl Signing<'_> {
    pub(crate) fn op(
        self,
        target: Target,
        parents: Frontier,
        auth_deps: Frontier,
        payload: Payload,
    ) -> Op {
        Op {
            rules: deve_ledger::RULES_V1,
            repo: self.repo,
            target,
            branch: self.branch,
            signer: self.key,
            author: self.author,
            grant: Some(self.grant),
            intent: self.intent,
            parents,
            auth_deps,
            payload,
        }
    }
}

struct Context<'a, 'cut, 'txn> {
    cut: &'cut CommandCut<'txn>,
    views: &'cut Views,
    /// The current views this command loads for the cache.
    loads: &'cut Loads,
    call: Call<'a>,
}

type Decision<'a> = Prepared<'a, Plan<'a>>;

fn refuse(code: Code, detail: Detail) -> Decision<'static> {
    Prepared::Refused {
        code,
        detail: detail.into(),
    }
}

impl<'cut> Context<'_, 'cut, '_> {
    /// The current tree of `branch` at its R `heads`, kept for the cache if
    /// it will keep it.
    fn current_tree(&self, branch: BranchId, heads: &Frontier) -> Result<Cow<'cut, TreeView>> {
        self.views.command_tree(self.loads, branch, heads, || {
            tree::tree(self.cut, heads, branch)
        })
    }

    /// The current text of `doc` at its R `heads`, as [`Self::current_tree`].
    fn current_text(
        &self,
        doc: DocId,
        branch: BranchId,
        heads: &Frontier,
    ) -> Result<Cow<'cut, TextView>> {
        self.views.command_text(self.loads, doc, branch, heads, || {
            self.cut
                .text_view(doc, heads, branch)?
                .ok_or(StoreError::StoreCorrupt("missing edit view"))
        })
    }
}

impl<'a> Context<'a, '_, '_> {
    fn op(
        &self,
        base: &CommandBase,
        target: Target,
        grant: OpId,
        parents: Frontier,
        auth_deps: Frontier,
        payload: Payload,
    ) -> Op {
        self.signing_for(base, grant)
            .op(target, parents, auth_deps, payload)
    }

    fn signing_for(&self, base: &CommandBase, grant: OpId) -> Signing<'a> {
        Signing {
            repo: self.call.repo,
            key: self.call.session.key,
            signer: self.call.signer,
            author: self.call.author,
            grant,
            intent: base.intent,
            branch: base.branch,
        }
    }

    fn single(&self, op: Op) -> Result<Decision<'a>> {
        let id = match graph::Graph::default().build_bounded(
            self.cut,
            &op,
            false,
            self.call.limits.body,
        )? {
            Ok(id) => id,
            Err(detail) => return Ok(refuse(Code::BaseNotRepresentable, detail)),
        };
        let detail = match &op.payload {
            Payload::Move(m) if matches!(m.child, NodeRef::New(_)) => Detail::Created(NodeId(id.0)),
            _ => Detail::None,
        };
        Ok(Prepared::Plan {
            plan: Plan {
                signer: self.call.signer,
                recipe: Recipe::Ops(Box::new([op])),
            },
            detail: detail.into(),
        })
    }
}

// Only the recipe knows how many bodies its method produces. The cut and
// temporary graph are gone before the store asks for the first signature.
enum Recipe<'a> {
    Edit(Box<edit::Build<'a>>),
    Ops(Box<[Op]>),
}

pub(crate) struct Plan<'a> {
    signer: &'a dyn DeviceSigner,
    recipe: Recipe<'a>,
}

impl FramePlan for Plan<'_> {
    fn frame_count(&self) -> usize {
        match self.recipe {
            Recipe::Ops(ref ops) => ops.len(),
            Recipe::Edit(ref edit) => edit.count,
        }
    }

    fn body(&self, index: usize) -> Result<Op> {
        match &self.recipe {
            Recipe::Ops(ops) => ops
                .get(index)
                .cloned()
                .ok_or(StoreError::StoreCorrupt("command recipe index")),
            Recipe::Edit(edit) => edit.body(index),
        }
    }

    fn advance(&self, id: OpId) {
        if let Recipe::Edit(edit) = &self.recipe {
            edit.advance(id);
        }
    }

    fn sign(&mut self, _: usize, body: &[u8]) -> std::result::Result<[u8; 64], DeviceSignError> {
        self.signer.sign_op_body(body)
    }
}
