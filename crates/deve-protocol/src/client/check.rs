//! Relationships that cannot be checked by the structural JSON decoder.
use super::Peer;
use deve_model::{RepoId, SignerKey, request::CommandMethod, wire::*};

const INLINE: u64 = 65536;

pub(super) struct Expected {
    original: Method,
    pub key: Option<SignerKey>,
    request: Option<(RequestId, Digest)>,
    // Per-method count, section, index, or window. Never retain the call.
    number: usize,
    version: u32,
    branch: Option<deve_model::BranchId>,
}

impl Expected {
    pub fn from_call(c: &Call<'_>, original: Method) -> Self {
        let mut e = Self {
            original,
            key: None,
            request: None,
            number: 0,
            version: 1,
            branch: None,
        };
        match c {
            Call::Hello(h) => {
                e.number = h.required_capabilities.len();
                e.version = h.version;
            }
            Call::SessionBind(b) => e.key = Some(b.key),
            Call::Command(w) => {
                e.key = Some(w.creating_key);
                e.request = Some((w.request_id, w.digest));
            }
            Call::EntrySubmit(w) => {
                e.key = Some(w.creating_key);
                e.request = Some((w.request_id, w.digest));
            }
            Call::WriteFinish(w) => {
                e.key = Some(w.creating_key);
                e.request = Some((w.request_id, w.digest));
            }
            Call::RequestStatus(s) => e.request = Some((s.request_id, s.digest)),
            Call::RequestDetail(d) => e.number = d.section.into(),
            Call::ViewInclusion(v) => e.number = v.ops.len(),
            Call::TreeResolve(t) => {
                e.number = t.components.len();
                e.branch = Some(t.branch);
            }
            Call::WriteBegin(w) => e.number = w.part_count as usize,
            Call::FrontierBegin(f) => e.number = f.part_count as usize,
            Call::WritePart(w) => e.number = w.index as usize,
            Call::FrontierPart(f) => e.number = f.index as usize,
            Call::StreamOpen(s) => e.number = s.window_bytes as usize,
            Call::StreamResume(s) => e.number = s.window_bytes as usize,
            _ => {}
        }
        e
    }

    pub fn compatible(&self) -> bool {
        self.version == 1 && self.number == 0
    }

    fn receipt(&self, r: &Receipt, repo: RepoId, peer: &Peer) -> bool {
        r.repo == repo
            && r.creating_key == peer.key
            && self.key.is_none_or(|key| key == r.creating_key)
            && self.request == Some((r.request_id, r.digest))
            && match &r.state {
                ReceiptState::Committed => {
                    r.detail_tag <= 4
                        && (r.detail_tag != 1 || r.op_count == 0)
                        && (self.original != Method::EntrySubmit
                            || (r.op_count > 0 && r.detail_tag == 0))
                }
                ReceiptState::Rejected(reason) => {
                    r.op_count == 0 && reason.code.detail_tag() == Some(r.detail_tag)
                }
            }
            && r.ops.len() as u64 == r.op_count.min(1024)
            && (r.detail_bytes <= INLINE) == r.detail.is_some()
            && r.detail
                .as_ref()
                .is_none_or(|d| d.0.len() as u64 == r.detail_bytes)
    }

    pub fn reply(&self, r: &Reply<'_>, repo: RepoId, peer: &Peer) -> bool {
        match r {
            Reply::Command(w) | Reply::EntrySubmit(w) | Reply::WriteFinish(w) => {
                let committed = match &w.outcome {
                    WriteOutcome::Receipt(r) => {
                        if !self.receipt(r, repo, peer) {
                            return false;
                        }
                        r.state == ReceiptState::Committed
                    }
                    WriteOutcome::Waiting(wait) => {
                        return self.original == Method::EntrySubmit
                            && wait.count > 0
                            && w.next_base.is_none();
                    }
                };
                let needs_base = match self.original {
                    Method::Command(
                        CommandMethod::BranchAliasPut | CommandMethod::BranchAliasRemove,
                    ) => false,
                    Method::Command(_) => true,
                    _ => false,
                };
                w.next_base.is_some() == (committed && needs_base)
                    && match &w.next_base {
                        Some(NextBase::Version(v)) => version(v),
                        _ => true,
                    }
            }
            Reply::RequestStatus(s) => match &s.outcome {
                StatusOutcome::Receipt(r) => self.receipt(r, repo, peer),
                _ => true,
            },
            Reply::RequestDetail(d) => match &d.content {
                DetailPage::Ops(_) => self.number == 1,
                DetailPage::Detail(b) => {
                    self.number == 2 && (1..=INLINE as usize).contains(&b.0.len())
                }
            },
            Reply::FrontierFinish(f) => version(&f.version),
            Reply::TreeResolve(t) => version(&t.version),
            Reply::TreeList(t) => {
                version(&t.version)
                    && progress(&t.nodes, &t.next)
                    && t.nodes
                        .windows(2)
                        .all(|p| (&p[0].name, p[0].id) < (&p[1].name, p[1].id))
            }
            Reply::ViewGet(v) => {
                version(&v.version)
                    && progress(&v.parts, &v.next)
                    && ordered(v.parts.iter().map(|p| match p {
                        ViewPart::Tree(nodes) => (None, nodes_ordered(nodes)),
                        ViewPart::Doc(d) => (
                            Some(d.doc),
                            d.runs.iter().map(|r| u64::from(r.len)).sum::<u64>()
                                == d.text.chars().count() as u64,
                        ),
                    }))
            }
            Reply::ViewCheckout(v) => {
                version(&v.version)
                    && progress(&v.parts, &v.next)
                    && ordered(v.parts.iter().map(|p| match p {
                        ExportPart::Tree(nodes) => (None, nodes_ordered(nodes)),
                        ExportPart::Doc(d) => (Some(d.doc), true),
                    }))
            }
            Reply::HistoryList(h) => {
                version(&h.version)
                    && progress(&h.rows, &h.next)
                    && h.rows.iter().all(|r| {
                        !r.more
                            || !r.parents.is_empty()
                            || !r.auth_deps.is_empty()
                            || match &r.payload {
                                HistoryPayload::Insert(p) => !p.text.is_empty(),
                                HistoryPayload::Revert(p) => !p.targets.is_empty(),
                                _ => false,
                            }
                    })
                    && h.rows.last().is_none_or(|r| !r.more || h.next.is_some())
            }
            Reply::AnchorList(a) => {
                version(&a.version)
                    && progress(&a.anchors, &a.next)
                    && a.anchors.iter().all(|row| version(&row.frontier))
            }
            Reply::IdentityGrants(g) => {
                version(&g.version)
                    && version(&g.governance)
                    && progress(&g.rows, &g.next)
                    && g.rows.iter().all(|r| {
                        let mut nonempty = !r.parents.is_empty() || !r.auth_deps.is_empty();
                        if let GrantPayload::Grant(p) = &r.payload {
                            if !p.authors.windows(2).all(|w| w[0].actor < w[1].actor) {
                                return false;
                            }
                            nonempty |= !p.authors.is_empty()
                                || matches!(&p.proposals,ProposalScope::List(l) if !l.is_empty());
                        }
                        !r.more || nonempty
                    })
                    && g.rows.last().is_none_or(|r| !r.more || g.next.is_some())
            }
            Reply::BranchAliasList(a) => {
                progress(&a.aliases, &a.next)
                    && a.aliases.iter().all(|r| !r.more || !r.name.is_empty())
                    && a.aliases.last().is_none_or(|r| !r.more || a.next.is_some())
            }
            Reply::ViewInclusion(v) => {
                version(&v.version)
                    && v.answers.len() == self.number
                    && v.answers
                        .iter()
                        .all(|a| a.state != InclusionState::Unknown || !a.visible)
            }
            Reply::FolderStatus(s) => s.path.0.starts_with(b"/") && !s.path.0.contains(&0),
            Reply::FolderForget(_) => true,
            Reply::RepoStatus(s) => s.readable_versions.windows(2).all(|v| v[0] < v[1]),
            Reply::WriteBegin(b) | Reply::FrontierBegin(b) => {
                b.upload_id > 0 && b.received as usize <= self.number
            }
            Reply::WritePart(p) | Reply::FrontierPart(p) => {
                p.received as usize > self.number && p.received <= peer.limits.parts
            }
            Reply::StreamOpen(s) | Reply::StreamResume(s) => {
                s.window_bytes >= peer.limits.window_min_bytes
                    && s.window_bytes as usize <= self.number
            }
            Reply::Hello(_)
            | Reply::SessionBind(_)
            | Reply::WriteAbort(_)
            | Reply::FrontierAbort(_)
            | Reply::FrontierHeads(_)
            | Reply::RequestMissing(_)
            | Reply::BranchAliasResolve(_)
            | Reply::StreamAck(_)
            | Reply::StreamClose(_) => true,
        }
    }

    pub fn error(&self, e: &Error<'_>, method: Method) -> bool {
        match e {
            Error::StoreCorrupt(d) | Error::StoreIo(d) | Error::CounterOverflow(d) => {
                d.outcome.is_some() == (method.class() == Class::Settling)
            }
            Error::IncompatibleClient(d) => {
                method == Method::Hello
                    && match &d.reason {
                        IncompatibleReason::Capability(c) => {
                            self.version == 1 && self.number > 0 && c.index == 0
                        }
                        // A host does not refuse a version that it says it speaks.
                        IncompatibleReason::Version(v) => !v.supported.contains(&self.version),
                    }
            }
            Error::InvalidPath(p) => {
                method == Method::TreeResolve && (p.component as usize) < self.number
            }
            Error::PathNotFound(p) | Error::PathNotADirectory(p) => {
                method == Method::TreeResolve
                    && version(&p.version)
                    && (p.component as usize) < self.number
            }
            Error::AmbiguousPath(p) => {
                Some(p.branch) == self.branch
                    && version(&p.version)
                    && (p.component as usize) < self.number
                    && !p.candidates.is_empty()
                    && p.candidates.windows(2).all(|w| w[0].id < w[1].id)
            }
            Error::BadSessionProof(_) | Error::BindNotAllowed(_) => method == Method::SessionBind,
            Error::RequestTooLarge(_) => method == Method::WriteBegin,
            Error::FrontierTooWide(_) => method == Method::FrontierBegin,
            Error::AssemblyLimit(_) => matches!(method, Method::WriteBegin | Method::FrontierBegin),
            Error::UnknownUpload(_) => matches!(
                method,
                Method::WritePart
                    | Method::WriteAbort
                    | Method::WriteFinish
                    | Method::FrontierPart
                    | Method::FrontierAbort
                    | Method::FrontierFinish
            ),
            Error::AssemblyBrokenIdentityChanged(_) => matches!(
                method,
                Method::WritePart | Method::WriteAbort | Method::WriteFinish
            ),
            Error::AssemblyBrokenIncomplete(_) => {
                matches!(method, Method::WriteFinish | Method::FrontierFinish)
            }
            Error::AssemblyBrokenGap(_)
            | Error::AssemblyBrokenInvalidBase64(_)
            | Error::AssemblyBrokenPartTooLarge(_)
            | Error::AssemblyBrokenPartChanged(_) => {
                matches!(method, Method::WritePart | Method::FrontierPart)
            }
            Error::CreatingKeyMismatch(_) => matches!(
                method,
                Method::Command(_) | Method::EntrySubmit | Method::WriteBegin
            ),
            Error::DigestMismatch(_) => {
                method.class() == Class::Settling || method == Method::FrontierFinish
            }
            Error::RepositoryMismatch(_)
            | Error::NotInitialized(_)
            | Error::InitLedgerNotEmpty(_) => method.class() == Class::Settling,
            Error::CommandNeedsHostSession(_) => {
                matches!(self.original, Method::Command(_) | Method::FolderForget)
            }
            Error::AuthorNotBound(_)
            | Error::ClockUnavailable(_)
            | Error::SignRefused(_)
            | Error::DeviceKeyUnavailable(_)
            | Error::BuilderDefect(_) => matches!(self.original, Method::Command(_)),
            Error::NeedsConfirmation(_) => method == Method::FolderForget,
            Error::FolderCorrupt(_)
            | Error::FolderVersionUnsupported(_)
            | Error::NoFolder(_)
            | Error::FolderAlreadyAttached(_)
            | Error::FolderInUse(_)
            | Error::FolderHalted(_)
            | Error::FolderRestored(_)
            | Error::FolderIo(_)
            | Error::FolderAuthorMissing(_) => {
                matches!(method, Method::FolderStatus | Method::FolderForget)
            }
            Error::InvalidAck(_) => method == Method::StreamAck,
            Error::ResourceExhaustedSubscriptions(_) => {
                matches!(method, Method::StreamOpen | Method::StreamResume)
            }
            Error::PageCursorInvalidReceiptChanged(_) => method == Method::RequestDetail,
            Error::PageCursorInvalidWaitingExpired(_) => method == Method::RequestMissing,
            Error::PageCursorInvalidAliasesChanged(_) => method == Method::BranchAliasList,
            Error::RequestConflict(_) => {
                method.class() == Class::Settling || method == Method::RequestDetail
            }
            _ => true,
        }
    }
}

fn progress<T>(items: &[T], next: &Option<Token>) -> bool {
    next.is_none() || !items.is_empty()
}
/// The fingerprint of a version with these heads, which are in increasing order (S2 §5.6).
pub fn fingerprint<'a>(count: u32, heads: impl Iterator<Item = &'a deve_model::OpId>) -> [u8; 32] {
    deve_model::request::record_checksum(&crate::parts::frontier_bytes(count, heads))
}
pub(super) fn version(v: &Version) -> bool {
    (v.count <= 64) == v.heads.is_some()
        && v.heads.as_ref().is_none_or(|heads| {
            heads.len() == v.count as usize && fingerprint(v.count, heads.iter()) == v.fingerprint
        })
}
fn nodes_ordered(nodes: &[Node<'_>]) -> bool {
    nodes.windows(2).all(|n| n[0].id < n[1].id)
}
fn ordered(parts: impl Iterator<Item = (Option<deve_model::DocId>, bool)>) -> bool {
    let mut previous = None;
    for (id, ok) in parts {
        if !ok || previous.is_some_and(|p| p > id) {
            return false;
        }
        previous = Some(id);
    }
    true
}
