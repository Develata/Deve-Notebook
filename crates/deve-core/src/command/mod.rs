//! Command preparation at the writer cut. No signature is requested here.

mod auth;
mod edit;
mod graph;
mod tree;

use crate::cache::Views;
pub use deve_ledger::store::DeviceSignError;
use deve_ledger::store::codec::Detail;
use deve_ledger::store::{
    CommandCut, CommandSettlement, FramePlan, Prepared, Result, StoreError, identity::GrantAtCut,
};
use deve_ledger::{MAX_ANCHOR_MESSAGE_LEN, MAX_ANCHOR_NAME_LEN, MAX_NAME_LEN};
use deve_model::code::{Code, InvalidParamsReason};
use deve_model::request::{Command, CommandBase, EditInput};
use deve_model::{ActorId, DocId, NodeId, NodeKind, Op, RepoId, SignerKey};
#[cfg(feature = "testkit")]
pub(crate) use edit::{NORMALIZED, Normalized};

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
    /// host key's unrevoked grants named no author, or several, at open.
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
    /// This build has no builder for the method.
    #[error("command not implemented in this build")]
    NotImplemented,
    /// The builder broke an invariant of its own. Nothing was recorded, the
    /// store is intact and the writer keeps running.
    #[error("command builder defect: {0}")]
    BuilderDefect(&'static str),
    /// Original writer failure.
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Row 1 errors, before any lookup or claim.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FieldError {
    /// None for whole text until the versioned diff limits exist.
    InvalidParams(Option<InvalidParamsReason>),
    /// The main branch cannot be rebound or removed.
    AliasReserved,
    /// Splices overlap or go backwards in the base.
    SplicesOutOfOrder,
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

pub(crate) fn fields(method: &Command<'_>, whole: bool) -> std::result::Result<(), FieldError> {
    use Command::*;
    use InvalidParamsReason::*;
    let invalid = |reason| FieldError::InvalidParams(Some(reason));
    match method {
        TreeRename { node, .. }
        | TreeMove { node, .. }
        | TreeDelete { node, .. }
        | TreeRestore { node, .. }
            if node.is_reserved() =>
        {
            Err(invalid(ReservedNode))
        }
        DocCreate { name, .. } | DirCreate { name, .. } | TreeRename { name, .. }
            if !(1..=MAX_NAME_LEN).contains(&name.len())
                || matches!(*name, "." | "..")
                || name.contains(['/', '\0']) =>
        {
            Err(invalid(InvalidName))
        }
        AnchorCreate { name, .. } if !(1..=MAX_ANCHOR_NAME_LEN).contains(&name.len()) => {
            Err(invalid(InvalidName))
        }
        AnchorCreate { message, .. } if message.len() > MAX_ANCHOR_MESSAGE_LEN => {
            Err(invalid(MessageTooLong))
        }
        BranchAliasPut { name: "main", .. } | BranchAliasRemove { name: "main", .. } => {
            Err(FieldError::AliasReserved)
        }
        DocEdit {
            input: EditInput::Whole(_),
            ..
        } if !whole => Err(FieldError::InvalidParams(None)),
        DocEdit {
            input: EditInput::Splices(list),
            ..
        } if list.windows(2).any(|pair| {
            pair[0]
                .pos
                .checked_add(pair[0].len)
                .is_none_or(|end| end > pair[1].pos)
        }) =>
        {
            Err(FieldError::SplicesOutOfOrder)
        }
        _ => Ok(()),
    }
}

pub(crate) enum Builder<'a> {
    Edit {
        doc: DocId,
        base: &'a CommandBase,
        merge: bool,
        input: &'a EditInput<'a>,
    },
    Create {
        base: &'a CommandBase,
        parent: NodeId,
        name: &'a str,
        kind: NodeKind,
    },
}

#[derive(Clone, Copy)]
pub(crate) struct EditLimits {
    pub(crate) diff: Option<crate::diff::DiffLimits>,
    pub(crate) body: usize,
}

/// One command as the engine received it.
pub(crate) struct Call<'a> {
    pub(crate) limits: EditLimits,
    pub(crate) session: Session,
    /// The request's author, equal to the session's once row 5 has passed.
    pub(crate) author: ActorId,
    pub(crate) repo: RepoId,
    pub(crate) now: Option<u64>,
    pub(crate) signer: &'a dyn DeviceSigner,
}

impl<'a> Builder<'a> {
    pub(crate) fn for_method(method: &'a Command<'_>) -> Option<Self> {
        match *method {
            Command::DocEdit {
                doc,
                ref base,
                merge,
                ref input,
            } => Some(Self::Edit {
                doc,
                base,
                merge,
                input,
            }),
            Command::DocCreate {
                ref base,
                parent,
                name,
            } => Some(Self::Create {
                base,
                parent,
                name,
                kind: NodeKind::Doc,
            }),
            Command::DirCreate {
                ref base,
                parent,
                name,
            } => Some(Self::Create {
                base,
                parent,
                name,
                kind: NodeKind::Dir,
            }),
            _ => None,
        }
    }

    pub(crate) fn prepare(
        self,
        cut: &CommandCut<'_>,
        views: &Views,
        call: Call<'a>,
        defect: &mut Option<crate::diff::DiffDefect>,
    ) -> Result<Decision<'a>> {
        if call.session.key != call.signer.public_key() {
            return Ok(Prepared::Unrecorded(Code::CommandNeedsHostSession));
        }
        if call.session.author != Some(call.author) {
            return Ok(Prepared::Unrecorded(Code::AuthorNotBound));
        }
        let grants = cut.grants(call.session.key)?;
        let context = Context {
            cut,
            views,
            call,
            grants,
        };
        match self {
            Self::Edit {
                doc,
                base,
                merge,
                input,
            } => context.edit(doc, base, merge, input, defect),
            Self::Create {
                base,
                parent,
                name,
                kind,
            } => context.create(base, parent, name, kind),
        }
    }
}

struct Context<'a, 'cut, 'txn> {
    cut: &'cut CommandCut<'txn>,
    views: &'cut Views,
    call: Call<'a>,
    grants: Vec<GrantAtCut>,
}

type Decision<'a> = Prepared<'a, Plan<'a>>;

fn refuse(code: Code, detail: Detail) -> Decision<'static> {
    Prepared::Refused {
        code,
        detail: detail.into(),
    }
}

// Only the recipe knows how many bodies its method produces. The cut and
// temporary graph are gone before the store asks for the first signature.
enum Recipe<'a> {
    Edit(Box<edit::Build<'a>>),
    Create(Box<Op>),
}

pub(crate) struct Plan<'a> {
    signer: &'a dyn DeviceSigner,
    recipe: Recipe<'a>,
}

impl FramePlan for Plan<'_> {
    fn frame_count(&self) -> usize {
        match self.recipe {
            Recipe::Create(_) => 1,
            Recipe::Edit(ref edit) => edit.count,
        }
    }

    fn body(&self, index: usize) -> Result<Op> {
        match (&self.recipe, index) {
            (Recipe::Create(op), 0) => Ok((**op).clone()),
            (Recipe::Edit(edit), _) => edit.body(index),
            _ => Err(StoreError::StoreCorrupt("command recipe index")),
        }
    }

    fn sign(&mut self, _: usize, body: &[u8]) -> std::result::Result<[u8; 64], DeviceSignError> {
        self.signer.sign_op_body(body)
    }
}
