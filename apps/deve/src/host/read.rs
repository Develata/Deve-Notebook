//! Reads on the engine thread: the versions the host has issued, the tokens it
//! has encoded, and the mapping of core's refusals to the wire. Core owns
//! every judgment of a position (N7); this module only turns a token into a
//! typed position and the page's next position back into a token.
mod list;
mod query;
mod tree;
mod view;

use view::Snapshot;

use super::{
    receipt::invalid,
    token::{PagePosition, PageShape, ReadPage, TokenError},
    versions::{HEADS_PER_PAGE, Held, Refs, VersionError, VersionLimits, fingerprint},
};
use deve_core::{At as CoreAt, Engine, GrantFragment, OpPosition, ReadError, Start};
use deve_ledger::store::{self, StoreError};
use deve_model as m;
use deve_model::{
    Frontier, OpId,
    wire::{self, Digest, Empty, Error, FrontierRef, ParamRule, Reply, Token},
};
use deve_protocol::parts::{Identity, Payload};
use sha2::{Digest as _, Sha256};
use std::{borrow::Cow, io, num::NonZeroUsize};

/// A version of at most this many heads travels in the answer.
const HEADS_IN_ANSWER: u32 = 64;

/// Most units a page of each method asks for before the encoded answer is
/// measured. An answer too large for the message is asked again with half the
/// units, down to one, so a bound that is too generous costs time, not an
/// answer. Units are elements or scalars, as in the wire document.
#[derive(Clone, Copy, Debug)]
pub struct PageUnits {
    /// `identity.grants`.
    pub grants: usize,
    /// Nodes of `tree.list`, and candidates of an ambiguous `tree.resolve`.
    pub nodes: usize,
    /// Units of a `view.get` or `view.checkout` page: a node, a scalar or an
    /// empty part costs one.
    pub view: usize,
    /// Units of a `history.list` page: a row's element or scalar.
    pub history: usize,
    /// Rows of `anchor.list`, at most 64.
    pub anchors: usize,
    /// Units of a `branch.alias.list` page: a name's scalar.
    pub aliases: usize,
}

impl Default for PageUnits {
    fn default() -> Self {
        Self {
            grants: 256,
            nodes: 128,
            view: 16 << 10,
            history: 256,
            anchors: 64,
            aliases: 1024,
        }
    }
}

/// What reads may hold and how much they ask for.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReadLimits {
    /// The registry of issued versions.
    pub versions: VersionLimits,
    /// Units a page asks for.
    pub units: PageUnits,
}

/// A read, owned so that it can wait in the engine's queue.
pub(super) enum Call {
    ViewInclusion(wire::ViewInclusion),
    IdentityGrants(wire::IdentityGrants),
    FrontierHeads(wire::FrontierHeads),
    TreeList(wire::TreeList),
    TreeResolve(wire::TreeResolve),
    ViewGet(wire::ViewGet),
    ViewCheckout(wire::ViewCheckout),
    HistoryList(wire::HistoryList),
    AnchorList {
        branch: m::BranchId,
        at: wire::At,
        name: Option<String>,
        page: Option<Token>,
    },
    BranchAliasList(wire::BranchAliasList),
    BranchAliasResolve(String),
}

impl Call {
    /// The read a decoded call asks for, or `None` when it is no read.
    pub fn owned(call: wire::Call<'_>) -> Option<Self> {
        use wire::Call as C;
        Some(match call {
            C::ViewInclusion(c) => Self::ViewInclusion(c),
            C::IdentityGrants(c) => Self::IdentityGrants(c),
            C::FrontierHeads(c) => Self::FrontierHeads(c),
            C::TreeList(c) => Self::TreeList(c),
            C::TreeResolve(c) => Self::TreeResolve(c),
            C::ViewGet(c) => Self::ViewGet(c),
            C::ViewCheckout(c) => Self::ViewCheckout(c),
            C::HistoryList(c) => Self::HistoryList(c),
            C::AnchorList(c) => Self::AnchorList {
                branch: c.branch,
                at: c.at,
                name: c.name.map(Into::into),
                page: c.page,
            },
            C::BranchAliasList(c) => Self::BranchAliasList(c),
            C::BranchAliasResolve(c) => Self::BranchAliasResolve(c.name.into()),
            _ => return None,
        })
    }
}

/// Why a read has no answer.
pub(super) enum Failure {
    /// The client's input is refused. The connection goes on.
    Refused(Error<'static>),
    /// The store failed. The host stops.
    Store(StoreError),
}

impl From<StoreError> for Failure {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

impl From<Error<'static>> for Failure {
    fn from(error: Error<'static>) -> Self {
        Self::Refused(error)
    }
}

impl From<VersionError> for Failure {
    fn from(error: VersionError) -> Self {
        match error {
            VersionError::TooWide => Self::Refused(Error::ResourceExhaustedVersions(Empty {})),
            // No name for a version can be drawn: nothing the client sent is
            // wrong, and a host that cannot name anything cannot go on.
            VersionError::Random => Self::Store(unnamed()),
        }
    }
}

fn unnamed() -> StoreError {
    StoreError::Io(io::Error::other("frontier_ref randomness"))
}

fn token_error() -> Error<'static> {
    invalid("page", ParamRule::Token)
}

/// The version a read named, before the store has judged it.
enum Named {
    Tip,
    Anchor(OpId),
    Set {
        frontier: Frontier,
        /// Set when a held ref named it.
        held: Option<Held>,
    },
}

/// Where a paged read begins.
enum Begin {
    First(CoreAt, Option<Held>),
    Next {
        frontier: Frontier,
        held: Option<Held>,
        position: Result<PagePosition, TokenError>,
    },
}

impl Begin {
    /// The held ref the call named its version by, if it did.
    fn held(&self) -> Option<Held> {
        match self {
            Begin::First(_, held) | Begin::Next { held, .. } => *held,
        }
    }
}

/// Units of one page, after `shrink` halvings.
fn limit(units: usize, shrink: u32) -> NonZeroUsize {
    NonZeroUsize::new((units >> shrink).max(1)).expect("at least one unit")
}

/// Engine-thread state of the read side.
pub(super) struct Reads {
    versions: Refs,
    units: PageUnits,
}

impl Reads {
    #[cfg(test)]
    pub fn new(limits: ReadLimits) -> Result<Self, VersionError> {
        let versions = super::versions::Versions::new(limits.versions)?;
        Ok(Self::shared(
            Refs::new(
                std::sync::Arc::new(std::sync::Mutex::new(versions)),
                Default::default(),
            ),
            limits.units,
        ))
    }

    pub fn shared(versions: Refs, units: PageUnits) -> Self {
        Self { versions, units }
    }

    /// Answer one read asking for at most `1 / 2^shrink` of a page's units.
    pub fn run(
        &mut self,
        engine: &mut Engine,
        call: &Call,
        shrink: u32,
    ) -> Result<Reply<'static>, Failure> {
        let _page = self.versions.answer();
        // What a page token of this call would bind; asked for by the paged
        // reads alone.
        let query = || query::of(call).expect("a paged read");
        match call {
            Call::ViewInclusion(c) => self.inclusion(engine, c),
            Call::IdentityGrants(c) => self.grants(engine, c, query(), shrink),
            Call::FrontierHeads(c) => self.heads(c),
            Call::TreeList(c) => self.tree_list(engine, c, query(), shrink),
            Call::TreeResolve(c) => self.tree_resolve(engine, c, query(), shrink),
            Call::ViewGet(c) => {
                let call = (c.branch, &c.at, &c.scope, c.page.as_ref());
                self.view(engine, Snapshot::Get, call, query(), shrink)
            }
            Call::ViewCheckout(c) => {
                let call = (c.branch, &c.at, &c.scope, c.page.as_ref());
                self.view(engine, Snapshot::Checkout, call, query(), shrink)
            }
            Call::HistoryList(c) => self.history_list(engine, c, query(), shrink),
            Call::AnchorList {
                branch,
                at,
                name,
                page,
            } => {
                let call = (*branch, at, name.as_deref(), page.as_ref());
                self.anchor_list(engine, call, query(), shrink)
            }
            Call::BranchAliasList(c) => self.alias_list(engine, c, shrink),
            Call::BranchAliasResolve(name) => self.alias_resolve(engine, name),
        }
    }

    /// Whether asking again with fewer units can help: the last attempt asked
    /// for more than one.
    pub fn can_shrink(&self, call: &Call, shrink: u32) -> bool {
        match call {
            Call::IdentityGrants(_) => (self.units.grants >> shrink) > 1,
            Call::TreeList(_) | Call::TreeResolve(_) => (self.units.nodes >> shrink) > 1,
            Call::ViewGet(_) | Call::ViewCheckout(_) => (self.units.view >> shrink) > 1,
            Call::HistoryList(_) => (self.units.history >> shrink) > 1,
            Call::AnchorList { .. } => (self.units.anchors.min(64) >> shrink) > 1,
            Call::BranchAliasList(_) => (self.units.aliases >> shrink) > 1,
            Call::BranchAliasResolve(_) => false,
            Call::ViewInclusion(_) | Call::FrontierHeads(_) => false,
        }
    }

    /// Register an uploaded Frontier. The assembly checked its size and its
    /// parts, and holds the bytes unchecked.
    pub fn register(&mut self, payload: &Payload) -> Result<Reply<'static>, Failure> {
        let Identity::Frontier(claimed) = payload.identity() else {
            unreachable!("a Frontier upload finishes as a Frontier");
        };
        let bytes = payload.bytes();
        let computed: Digest = Sha256::digest(bytes).into();
        if computed != claimed {
            return Err(Error::DigestMismatch(wire::ComputedDigest { computed }).into());
        }
        let (count, ids) = bytes
            .split_first_chunk::<4>()
            .filter(|(_, ids)| ids.len() % 32 == 0)
            .ok_or_else(|| invalid("total_bytes", ParamRule::Value))?;
        if u32::from_be_bytes(*count) as usize != ids.len() / 32 {
            return Err(invalid("heads", ParamRule::Mismatch).into());
        }
        let ids: Box<[OpId]> = ids
            .chunks_exact(32)
            .map(|id| OpId(id.try_into().expect("32 bytes")))
            .collect();
        if !ids.is_sorted_by(|a, b| a < b) {
            return Err(invalid("heads", ParamRule::Order).into());
        }
        let _page = self.versions.answer();
        let held = self.versions.register(ids)?;
        Ok(Reply::FrontierFinish(wire::FrontierFinishResult {
            version: self.wire_version(held),
        }))
    }

    fn heads(&mut self, call: &wire::FrontierHeads) -> Result<Reply<'static>, Failure> {
        match self.versions.heads_page(call.frontier_ref, call.page) {
            None => Err(Error::FrontierRefExpired(Empty {}).into()),
            Some(Err(_)) => Err(invalid("page", ParamRule::NoSuchPage).into()),
            Some(Ok(page)) => {
                debug_assert!(page.len() <= HEADS_PER_PAGE);
                Ok(Reply::FrontierHeads(wire::FrontierHeadsResult {
                    heads: page,
                }))
            }
        }
    }

    fn inclusion(
        &mut self,
        engine: &Engine,
        call: &wire::ViewInclusion,
    ) -> Result<Reply<'static>, Failure> {
        let (at, held) = match self.name(&call.at, false)? {
            Named::Tip => (CoreAt::Tip, None),
            Named::Anchor(id) => (CoreAt::Anchor(id), None),
            Named::Set { frontier, held } => (CoreAt::Frontier(frontier), held),
        };
        let (version, answers) = engine
            .view_inclusion(call.branch, &at, &call.ops)
            .map_err(|e| self.refusal(e))?;
        let version = self.issue(held, Cow::Owned(version), &[])?;
        let answers = answers
            .into_iter()
            .map(|a| wire::Inclusion {
                state: match a.state {
                    deve_core::InclusionState::Included => wire::InclusionState::Included,
                    deve_core::InclusionState::CommittedAfter => {
                        wire::InclusionState::CommittedAfter
                    }
                    deve_core::InclusionState::Unknown => wire::InclusionState::Unknown,
                },
                visible: a.visible,
            })
            .collect();
        Ok(Reply::ViewInclusion(wire::ViewInclusionResult {
            version,
            answers,
        }))
    }

    fn grants(
        &mut self,
        engine: &Engine,
        call: &wire::IdentityGrants,
        query: Digest,
        shrink: u32,
    ) -> Result<Reply<'static>, Failure> {
        let limit = limit(self.units.grants, shrink);
        let begin = self.begin(&call.at, call.page.as_ref(), PageShape::History, query)?;
        let start = self.start(engine, None, &begin, op_position)?;
        let (page, governance) = engine
            .identity_grants_page(start, call.grantee, limit)
            .map_err(|e| self.refusal(e))?;
        let held = self.issue_held(begin.held(), page.version, &[])?;
        let next = match page.next {
            None => None,
            Some(position) => Some(self.op_token(held, query, position)?),
        };
        let rows = page.items.into_iter().map(grant_row).collect();
        let version = self.wire_version(held);
        let governance = self.issue(None, Cow::Owned(governance), &[held.fref])?;
        Ok(Reply::IdentityGrants(wire::IdentityGrantsResult {
            version,
            governance,
            rows,
            next,
        }))
    }

    /// Steps 2 to 4 of a read's own checks, and the start of the walk.
    fn begin(
        &mut self,
        at: &wire::At,
        page: Option<&Token>,
        shape: PageShape,
        query: Digest,
    ) -> Result<Begin, Failure> {
        let named = self.name(at, page.is_some())?;
        let Some(token) = page else {
            return Ok(match named {
                Named::Tip => Begin::First(CoreAt::Tip, None),
                Named::Anchor(id) => Begin::First(CoreAt::Anchor(id), None),
                Named::Set { frontier, held } => Begin::First(CoreAt::Frontier(frontier), held),
            });
        };
        let Named::Set { frontier, held } = named else {
            unreachable!("a read with a page names its version by its heads");
        };
        let (token_query, token_version, position) =
            ReadPage::split(&token.0, shape).map_err(|_| token_error())?;
        let version = match held {
            Some(held) => held.fingerprint,
            None => {
                let ids: Vec<OpId> = frontier.iter().copied().collect();
                fingerprint(&ids)
            }
        };
        if token_query != query || token_version != version {
            return Err(token_error().into());
        }
        Ok(Begin::Next {
            frontier,
            held,
            position,
        })
    }

    /// Where core starts: the call's own version, or the token's position
    /// at the heads it names. A position that did not parse is judged after
    /// the heads (step 5), then as a damaged token (step 6).
    fn start<'b, P>(
        &mut self,
        engine: &Engine,
        branch: Option<m::BranchId>,
        begin: &'b Begin,
        parse: impl FnOnce(&PagePosition) -> Option<P>,
    ) -> Result<Start<'b, P>, Failure> {
        match begin {
            Begin::First(at, _) => Ok(Start::At(at)),
            Begin::Next {
                frontier, position, ..
            } => match position.as_ref().ok().and_then(parse) {
                Some(position) => Ok(Start::Continue(frontier, position)),
                None => Err(self.malformed(engine, branch, frontier)),
            },
        }
    }

    /// The token for the position a page ends before.
    fn next_token(
        &self,
        held: Held,
        query: Digest,
        position: PagePosition,
    ) -> Result<Token, Failure> {
        let page = ReadPage {
            query,
            version: held.fingerprint,
            position,
        };
        let bytes = page
            .encode()
            .map_err(|_| StoreError::StoreCorrupt("an unencodable position"))?;
        Ok(wire::Bytes(bytes))
    }

    /// The token of a `history.list` or `identity.grants` position.
    fn op_token(&self, held: Held, query: Digest, at: OpPosition) -> Result<Token, Failure> {
        let (height, op) = at.key;
        let position = PagePosition::History(height, op, at.field, to_u32(at.offset)?);
        self.next_token(held, query, position)
    }

    /// Steps 2 and 3: the version a call names, which a held ref resolves.
    fn name(&mut self, at: &wire::At, paged: bool) -> Result<Named, Failure> {
        Ok(match at {
            wire::At::Tip | wire::At::Anchor(_) if paged => {
                return Err(invalid("at", ParamRule::Value).into());
            }
            wire::At::Tip => Named::Tip,
            wire::At::Anchor(id) => Named::Anchor(*id),
            wire::At::Frontier(frontier) => Named::Set {
                frontier: frontier.clone(),
                held: None,
            },
            wire::At::FrontierRef(fref) => {
                let (held, ids) = self
                    .versions
                    .resolve(*fref)
                    .ok_or(Error::FrontierRefExpired(Empty {}))?;
                Named::Set {
                    frontier: ids.into_iter().collect(),
                    held: Some(held),
                }
            }
        })
    }

    /// A position that did not parse still has to meet the heads check first
    /// (step 5), and then it is a damaged token (step 6).
    fn malformed(
        &mut self,
        engine: &Engine,
        branch: Option<m::BranchId>,
        heads: &Frontier,
    ) -> Failure {
        match engine.require_heads(branch, heads) {
            Ok(()) => token_error().into(),
            Err(e) => self.refusal(e),
        }
    }

    /// The version of a command's next base. `None`: the set is too wide to
    /// hold, which withholds the base and never the receipt (P6, O5). A set
    /// that is held keeps its reference, so a resend names it again.
    pub fn next_base(&mut self, frontier: Frontier) -> store::Result<Option<wire::Version>> {
        let _page = self.versions.answer();
        match self.versions.register(frontier.iter().copied().collect()) {
            Ok(held) => Ok(Some(self.wire_version(held))),
            Err(VersionError::TooWide) => Ok(None),
            Err(VersionError::Random) => Err(unnamed()),
        }
    }

    /// The wire form of a version a stream sends.
    pub fn version(&mut self, version: &Frontier) -> Result<wire::Version, Failure> {
        let _page = self.versions.answer();
        self.issue(None, Cow::Owned(version.clone()), &[])
    }

    /// The wire form of a version this read returned.
    fn issue(
        &mut self,
        held: Option<Held>,
        version: Cow<'_, Frontier>,
        pins: &[FrontierRef],
    ) -> Result<wire::Version, Failure> {
        let held = self.issue_held(held, version, pins)?;
        Ok(self.wire_version(held))
    }

    /// A version borrowed from the call's own heads is the set the call's ref
    /// already holds. Any other enters the registry, which finds an equal set
    /// that is there already. `pins` are the refs this answer has named: they
    /// must stay.
    fn issue_held(
        &mut self,
        held: Option<Held>,
        version: Cow<'_, Frontier>,
        pins: &[FrontierRef],
    ) -> Result<Held, Failure> {
        if let (Some(held), Cow::Borrowed(_)) = (held, &version) {
            return Ok(held);
        }
        let ids: Box<[OpId]> = version.iter().copied().collect();
        Ok(self.versions.register_pinned(ids, pins)?)
    }

    fn wire_version(&mut self, held: Held) -> wire::Version {
        let heads = (held.count <= HEADS_IN_ANSWER)
            .then(|| self.versions.resolve(held.fref).map(|(_, ids)| ids))
            .flatten();
        wire::Version {
            count: held.count,
            fingerprint: held.fingerprint,
            frontier_ref: held.fref,
            heads,
        }
    }

    /// Core's refusals, mapped. Only a storage failure stops the host.
    fn refusal(&mut self, error: ReadError) -> Failure {
        match self.refuse(error) {
            Ok(error) => Failure::Refused(error),
            Err(failure) => failure,
        }
    }

    fn refuse(&mut self, error: ReadError) -> Result<Error<'static>, Failure> {
        Ok(match error {
            ReadError::Store(e) => return Err(Failure::Store(e)),
            ReadError::UnknownBase => Error::UnknownBase(Empty {}),
            ReadError::UnknownAnchor => Error::UnknownAnchor(Empty {}),
            ReadError::AnchorBranchMismatch(branch) => {
                Error::AnchorBranchMismatch(wire::AnchorBranch { branch })
            }
            ReadError::PageCursorInvalid => token_error(),
            ReadError::FrontierUnknown => Error::PageCursorInvalidFrontierUnknown(Empty {}),
            ReadError::AliasesChanged => Error::PageCursorInvalidAliasesChanged(Empty {}),
            ReadError::InvalidPath { component } => Error::InvalidPath(wire::PathPosition {
                component: to_u32(component)?,
            }),
            ReadError::PathNotFound {
                version,
                parent,
                component,
            } => Error::PathNotFound(Box::new(self.path_failure(version, parent, component)?)),
            ReadError::PathNotADirectory {
                version,
                parent,
                component,
            } => Error::PathNotADirectory(Box::new(self.path_failure(version, parent, component)?)),
            // The wire doors return an ambiguity as a page, never as an error.
            ReadError::AmbiguousPath(_) => unreachable!("raised by the unpaged door only"),
        })
    }

    fn path_failure(
        &mut self,
        version: Frontier,
        parent: m::NodeId,
        component: usize,
    ) -> Result<wire::PathFailure, Failure> {
        Ok(wire::PathFailure {
            version: self.issue(None, Cow::Owned(version), &[])?,
            parent,
            component: to_u32(component)?,
        })
    }
}

fn to_u32(n: usize) -> Result<u32, Failure> {
    u32::try_from(n).map_err(|_| StoreError::StoreCorrupt("an offset past u32").into())
}

/// A position of a `history.list` or `identity.grants` token.
fn op_position(position: &PagePosition) -> Option<OpPosition> {
    match position {
        PagePosition::History(height, op, field, offset) => Some(OpPosition {
            key: (*height, *op),
            field: *field,
            offset: *offset as usize,
        }),
        _ => None,
    }
}

pub(super) fn node_row(node: deve_core::Node) -> wire::Node<'static> {
    wire::Node {
        id: node.id,
        parent: node.parent,
        name: node.name.into(),
        kind: node.kind,
    }
}

/// A grant's fields as the wire has them.
pub(crate) fn grant_of(g: m::Grant) -> wire::Grant<'static> {
    wire::Grant {
        grantee: g.grantee,
        authors: g
            .authors
            .into_iter()
            .map(|a| wire::AuthorEntry {
                actor: a.actor,
                kind: a.kind,
                label: a.label.into(),
            })
            .collect(),
        main: g.main,
        proposals: match g.proposals {
            m::ProposalScope::None => wire::ProposalScope::None,
            m::ProposalScope::Any => wire::ProposalScope::Any,
            m::ProposalScope::List(list) => wire::ProposalScope::List(list.into_iter().collect()),
        },
        caps: g.caps.0,
        lease_term: g.lease_term,
        enrolment: g.enrolment,
        label: g.label.into(),
    }
}

fn grant_row(fragment: GrantFragment) -> wire::GrantRow<'static> {
    let GrantFragment { position, op, last } = fragment;
    let payload = match op.payload {
        m::Payload::Grant(g) => wire::GrantPayload::Grant(grant_of(g)),
        m::Payload::Revocation(r) => wire::GrantPayload::Revocation(wire::Revocation {
            grant: r.grant,
            reason: r.reason,
        }),
        _ => unreachable!("a governance listing holds grants and revocations"),
    };
    wire::GrantRow {
        op_id: position.key.1,
        signer: op.signer,
        intent: op.intent,
        parents: op.parents,
        auth_deps: op.auth_deps,
        payload,
        more: !last,
    }
}
