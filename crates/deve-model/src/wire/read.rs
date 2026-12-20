//! Versions, scopes and read pages.

use super::*;
use crate::request::{MAX_ANCHOR_MESSAGE_LEN, MAX_ANCHOR_NAME_LEN, MAX_NAME_LEN};

object! { Version {
    count: u32,
    fingerprint: Digest,
    frontier_ref: FrontierRef,
    heads: Option<Vec<OpId>> => @optional |r, o| decode::set(r, o, 0, 64),
} }

variants! { At {
    Tip => "tip",
    Frontier(Frontier) => "frontier",
    FrontierRef(FrontierRef) => "frontier_ref",
    Anchor(OpId) => "anchor",
} }

variants! { Scope {
    Tree => "tree",
    Doc(DocId) => "doc",
    Docs(Vec<DocId>; |r, o| decode::set(r, o, 0, 30000)) => "docs",
    Repository => "repository",
} }

choice_codec! { NodeKind {
    Dir => "dir",
    Doc => "doc",
} }

object! { Node<'a> {
    id: NodeId,
    parent: NodeId,
    name: Text<'a> => |r, _| decode::bounded_text(r, 1, MAX_NAME_LEN),
    kind: NodeKind,
} }

object! { Run {
    op: OpId,
    offset: u32,
    len: u32 => nonzero,
    author: ActorId,
} }

object! { TreeList {
    branch: BranchId,
    at: At,
    parent: NodeId,
    page: Option<Token>,
} }

object! { TreeListResult<'a> {
    version: Version,
    nodes: Vec<Node<'a>>,
    next: Option<Token>,
} }

variants! { TreeRoot {
    Root => "root",
    Trash => "trash",
} }

object! { TreeResolve<'a> {
    branch: BranchId,
    at: At,
    root: TreeRoot,
    components: Vec<Text<'a>> => components,
    page: Option<Token>,
} }

object! { TreeResolveResult {
    version: Version,
    id: NodeId,
    kind: NodeKind,
} }

object! { ViewGet {
    branch: BranchId,
    at: At,
    scope: Scope,
    page: Option<Token>,
} }

object! { ViewGetResult<'a> {
    version: Version,
    parts: Vec<ViewPart<'a>>,
    next: Option<Token>,
} }

variants! { ViewPart<'a> {
    Tree(Vec<Node<'a>>) => "tree",
    Doc(DocPart<'a>) => "doc",
} }

object! { DocPart<'a> {
    doc: DocId,
    text: Text<'a>,
    runs: Vec<Run>,
} }

object! { ViewCheckout {
    branch: BranchId,
    at: At,
    scope: Scope,
    page: Option<Token>,
} }

object! { ViewCheckoutResult<'a> {
    version: Version,
    parts: Vec<ExportPart<'a>>,
    next: Option<Token>,
} }

variants! { ExportPart<'a> {
    Tree(Vec<Node<'a>>) => "tree",
    Doc(ExportDoc<'a>) => "doc",
} }

object! { ExportDoc<'a> {
    doc: DocId,
    text: Text<'a>,
} }

object! { HistoryFilter {
    author: Option<ActorId>,
    intent: Option<IntentId>,
} }

object! { HistoryList {
    branch: BranchId,
    at: At,
    doc: DocId,
    filter: Option<HistoryFilter>,
    page: Option<Token>,
} }

object! { HistoryListResult<'a> {
    version: Version,
    rows: Vec<HistoryRow<'a>>,
    next: Option<Token>,
} }

object! { HistoryRow<'a> {
    op_id: OpId,
    branch: BranchId,
    author: ActorId,
    signer: SignerKey,
    grant: OpId,
    intent: IntentId,
    received_ms_local: Option<u64>,
    parents: Frontier,
    auth_deps: Frontier,
    payload: HistoryPayload<'a>,
    more: bool,
} }

variants! { HistoryPayload<'a> {
    Insert(InsertPayload<'a>) => "insert",
    Delete(DeletePayload) => "delete",
    Undo(UndoPayload) => "undo",
    Revert(RevertPayload) => "revert",
} }

object! { InsertPayload<'a> {
    pos: u32,
    text: Text<'a>,
} }

object! { DeletePayload {
    pos: u32,
    len: u32,
} }

object! { UndoPayload {
    target_author: ActorId,
    target_intent: IntentId,
} }

object! { RevertPayload {
    targets: Frontier,
} }

object! { AnchorList<'a> {
    branch: BranchId,
    at: At,
    name: Option<Text<'a>>,
    page: Option<Token>,
} }

object! { AnchorListResult<'a> {
    version: Version,
    anchors: Vec<AnchorRow<'a>> => |r, o| decode::list(r, o, 0, 64),
    next: Option<Token>,
} }

object! { AnchorRow<'a> {
    id: OpId,
    name: Text<'a> => |r, _| decode::bounded_text(r, 1, MAX_ANCHOR_NAME_LEN),
    message: Text<'a> => |r, _| decode::bounded_text(r, 0, MAX_ANCHOR_MESSAGE_LEN),
    frontier: Version,
} }

object! { IdentityGrants {
    at: At,
    grantee: Option<SignerKey>,
    page: Option<Token>,
} }

object! { IdentityGrantsResult<'a> {
    version: Version,
    governance: Version,
    rows: Vec<GrantRow<'a>>,
    next: Option<Token>,
} }

object! { GrantRow<'a> {
    op_id: OpId,
    signer: SignerKey,
    intent: IntentId,
    parents: Frontier,
    auth_deps: Frontier,
    payload: GrantPayload<'a>,
    more: bool,
} }

variants! { GrantPayload<'a> {
    Grant(Grant<'a>) => "grant",
    Revocation(Revocation) => "revocation",
} }

object! { Grant<'a> {
    grantee: SignerKey,
    authors: Vec<AuthorEntry<'a>>,
    main: bool,
    proposals: ProposalScope,
    caps: u16,
    lease_term: u64,
    enrolment: Option<Digest>,
    label: Text<'a> => |r, _| decode::bounded_text(r, 0, 128),
} }

object! { AuthorEntry<'a> {
    actor: ActorId,
    kind: ActorKind,
    label: Text<'a> => |r, _| decode::bounded_text(r, 0, 128),
} }

choice_codec! { ActorKind {
    Person => "person",
    Agent => "agent",
    ExternalEditor => "external_editor",
    Plugin => "plugin",
    Peer => "peer",
} }

variants! { ProposalScope {
    None => "none",
    Any => "any",
    List(std::collections::BTreeSet<BranchId>) => "list",
} }

object! { Revocation {
    grant: OpId,
    reason: RevocationReason,
} }

choice_codec! { RevocationReason {
    Revoked => "revoked",
    LeaseExpired => "lease_expired",
} }

object! { BranchAliasList {
    page: Option<Token>,
} }

object! { BranchAliasListResult<'a> {
    aliases: Vec<AliasRow<'a>>,
    next: Option<Token>,
} }

object! { AliasRow<'a> {
    branch: BranchId,
    name: Text<'a>,
    more: bool,
} }

object! { BranchAliasResolve<'a> {
    name: Text<'a>,
} }

object! { BranchAliasResolveResult {
    branch: Option<BranchId>,
} }

object! { FrontierHeads {
    frontier_ref: FrontierRef,
    page: u32,
} }

object! { FrontierHeadsResult {
    heads: Vec<OpId> => |r, o| decode::set(r, o, 1, 1024),
} }

object! { ViewInclusion {
    branch: BranchId,
    at: At,
    ops: Vec<OpId>,
} }

object! { ViewInclusionResult {
    version: Version,
    answers: Vec<Inclusion>,
} }

object! { Inclusion {
    state: InclusionState,
    visible: bool,
} }

variants! { InclusionState {
    Included => "included",
    CommittedAfter => "committed_after",
    Unknown => "unknown",
} }

fn nonzero(raw: Raw<'_>, options: Options) -> Result<u32> {
    let n = u32::decode(raw, options)?;
    if n == 0 {
        return Err(ParamRule::Value.into());
    }
    Ok(n)
}

fn components(raw: Raw<'_>, options: Options) -> Result<Vec<Text<'_>>> {
    let mut width = 2; // Brackets.
    let items = decode::scan(raw, |index, item| {
        let s = crate::json::parse::string(item)?;
        width += 2 + usize::from(index != 0);
        crate::json::parse::unescape(s, |part| width += part.encoded_len() - 2)
    })?;
    if width > MESSAGE_BYTES - 4096 {
        return Err(ParamRule::Length.into());
    }
    items.map(|v| Text::decode(v, options))
}
