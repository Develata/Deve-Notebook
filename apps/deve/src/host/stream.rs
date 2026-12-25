//! Streams on the engine thread (P6 part 7): a run of pushes per pull, each
//! rebuilt from the stream's position and offset and encoded. Between pulls the
//! host holds no page, view or read transaction of a stream (S2 §5.4).
//!
//! A push takes at most `pull.room` bytes: a message, or the window if that is
//! smaller. One piece of content always fits an empty push there, so a stream
//! never stands still. The widest pieces are a tree change with two names of
//! 255 bytes, escaped six times, and an end that lists 64 heads; both are under
//! [MIN_WINDOW_BYTES], which `boot` requires of the smallest window.
//!
//! A snapshot's first part leaves [BEGIN_ROOM] of that, so that it fits the
//! window of a client that has not yet acknowledged `snapshot.begin`.

use super::{
    log::{Event, Log},
    read::{self, Reads},
    receipt::invalid,
    token::LiveCursor,
    versions::fingerprint,
};
use deve_core::{
    Engine, ReadError, Scope, StreamChange, StreamLimit, StreamOffset, StreamStep, Taken,
    TreeChange as CoreTreeChange, WidePart, WidePosition,
};
use deve_ledger::store::{DeliveryPosition, LiveCutInvalid, StoreError};
use deve_model::{
    BranchId, Frontier, OpId, RepoId,
    json::{Encode, Outgoing},
    wire::{self, *},
};
use deve_protocol::server::{Cursor, Page, Position, Pull, Resumed, SnapshotNext, StreamScope};
use std::{borrow::Cow, num::NonZeroUsize};

/// The smallest window the host may grant: it holds the widest single push.
pub(super) const MIN_WINDOW_BYTES: u32 = 16 << 10;
/// More than the widest `snapshot.begin`.
const BEGIN_ROOM: usize = MIN_WINDOW_BYTES as usize / 2;
/// The staged charge of a change, the least a change can cost.
const LEAST_CHANGE: u64 = 104;

/// What a live cursor of this host is bound to.
#[derive(Clone, Copy)]
pub(super) struct Binding {
    /// SHA-256 of the instance bytes.
    pub instance_hash: Digest,
    pub repo: RepoId,
    /// The delivery generation the host opened at.
    pub generation: [u8; 16],
}

impl Binding {
    fn cursor(
        &self,
        branch: BranchId,
        scope: StreamScope,
        at: DeliveryPosition,
        version: Digest,
    ) -> Token {
        let cursor = LiveCursor {
            instance_hash: self.instance_hash,
            generation: at.generation,
            repo: self.repo,
            branch,
            doc: doc(scope),
            n: at.number,
            prefix: at.fingerprint,
            version,
        };
        Bytes(cursor.encode())
    }

    /// The commit a live cursor of this host, branch and scope names. It asks
    /// nothing of the engine, so an acknowledgement never waits for it.
    pub fn applied(&self, cursor: &Token, branch: BranchId, scope: StreamScope) -> Option<u64> {
        let c = LiveCursor::decode(&cursor.0).ok()?;
        (c.instance_hash == self.instance_hash
            && c.generation == self.generation
            && c.repo == self.repo
            && c.branch == branch
            && c.doc == doc(scope))
        .then_some(c.n)
    }
}

fn doc(scope: StreamScope) -> Option<deve_model::DocId> {
    match scope {
        StreamScope::Tree => None,
        StreamScope::Doc(doc) => Some(doc),
    }
}

fn core_scope(scope: StreamScope) -> Scope {
    match scope {
        StreamScope::Tree => Scope::Tree,
        StreamScope::Doc(doc) => Scope::Document(doc),
    }
}

fn delivery(at: Position) -> DeliveryPosition {
    DeliveryPosition {
        generation: at.generation,
        number: at.number,
        fingerprint: at.prefix,
    }
}

fn position(at: DeliveryPosition) -> Position {
    Position {
        generation: at.generation,
        number: at.number,
        prefix: at.fingerprint,
    }
}

fn digest(version: &Frontier) -> Digest {
    let ids: Vec<OpId> = version.iter().copied().collect();
    fingerprint(&ids)
}

fn live(at: DeliveryPosition) -> Cursor {
    Cursor::Live {
        at: position(at),
        change: 0,
        scalars: 0,
        part: 0,
        staged: 0,
    }
}

/// Why a pull gives no push of content: the store failed, or the stream ends.
pub(super) enum End {
    Store(StoreError),
    Reset(ErrorCode, Option<u64>),
}

impl From<StoreError> for End {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

const EVICTED: End = End::Reset(ErrorCode::CursorInvalidEvicted, None);

pub(super) struct Streams<'a> {
    pub engine: &'a mut Engine,
    pub reads: &'a mut Reads,
    pub binding: &'a Binding,
    pub snapshot_bytes: u64,
    /// Most units a page of a snapshot asks for before it is measured.
    pub units: usize,
    pub log: Option<&'a Log>,
}

impl Streams<'_> {
    /// Judge `stream.resume`, in the order of the wire document (W18).
    pub fn resume(
        &mut self,
        call: &wire::StreamResume,
    ) -> Result<Result<Resumed, Box<Error<'static>>>, StoreError> {
        let refused = |e: Error<'static>| Ok(Err(Box::new(e)));
        let Ok(cursor) = LiveCursor::decode(&call.cursor.0) else {
            return refused(invalid("cursor", ParamRule::Token));
        };
        let scope = match &call.scope {
            wire::Scope::Tree => StreamScope::Tree,
            wire::Scope::Doc(doc) => StreamScope::Doc(*doc),
            _ => unreachable!("the codec refuses a wide scope"),
        };
        if cursor.instance_hash != self.binding.instance_hash
            || cursor.repo != self.binding.repo
            || cursor.generation != self.binding.generation
        {
            return refused(Error::CursorInvalidNewGeneration(Empty {}));
        }
        if cursor.branch != call.branch || cursor.doc != doc(scope) {
            return refused(Error::CursorInvalidScopeMismatch(Empty {}));
        }
        let at = DeliveryPosition {
            generation: cursor.generation,
            number: cursor.n,
            fingerprint: cursor.prefix,
        };
        let version = match self
            .engine
            .stream_resume(call.branch, core_scope(scope), at)?
        {
            Ok(version) => version,
            Err(reason) => {
                return refused(match reason {
                    LiveCutInvalid::NewGeneration => Error::CursorInvalidNewGeneration(Empty {}),
                    LiveCutInvalid::AheadOfHead => Error::CursorInvalidAheadOfHead(Empty {}),
                    LiveCutInvalid::Evicted => Error::CursorInvalidEvicted(Empty {}),
                    LiveCutInvalid::PrefixMismatch => Error::CursorInvalidPrefixMismatch(Empty {}),
                });
            }
        };
        if cursor.version != call.frontier_fingerprint || digest(&version) != cursor.version {
            return refused(Error::CursorInvalidStateMismatch(Empty {}));
        }
        Ok(Ok(Resumed {
            branch: call.branch,
            scope: call.scope.clone(),
            window_bytes: call.window_bytes,
            from: position(at),
        }))
    }

    /// The run `pull` asks for: its push, and those that follow it, as many as
    /// `pull.pushes` and `pull.bytes` allow. Each is built as a pull of its own
    /// would build it, at most one commit a call of core.
    pub fn run(&mut self, pull: &Pull) -> Result<Vec<Page>, StoreError> {
        let mut pull = *pull;
        // The first push into an empty Vec allocates four slots. For a
        // one-push limit that alone exceeds the 512 bytes for bookkeeping.
        let mut pages = Vec::with_capacity(usize::from(pull.pushes == 1));
        let mut bytes = 0;
        for _ in 0..pull.pushes {
            let loads = self.engine.view_loads();
            let mut page = self.page(&pull)?;
            let Page::Push { text, next, .. } = &mut page else {
                // The tip or a reset ends the run.
                pages.push(page);
                break;
            };
            let len = text.len();
            text.shrink_to_fit();
            bytes += len;
            pull.cursor = *next;
            pull.message += 1;
            pages.push(page);
            // A page past the bound is handed on too: the session refuses it
            // and learns its length, so it is not built again before there is
            // credit for it. Where another as long as this one would not fit,
            // none is built. A page that had to replay a view ends the run
            // too: the view may not be kept, and the next page would replay it
            // again.
            if bytes + len > pull.bytes || self.engine.view_loads() != loads {
                break;
            }
        }
        Ok(pages)
    }

    /// The push `pull` asks for.
    fn page(&mut self, pull: &Pull) -> Result<Page, StoreError> {
        let result = match pull.cursor {
            Cursor::Open => self.open(pull),
            Cursor::Snapshot {
                at,
                next,
                part,
                staged,
            } => self.snapshot(pull, delivery(at), next, part, staged),
            Cursor::Live {
                at,
                change,
                scalars,
                part,
                staged,
            } => {
                let offset = StreamOffset {
                    change: change as usize,
                    scalars,
                };
                self.commit(pull, delivery(at), offset, part, staged)
            }
            Cursor::CommitEnd {
                next,
                parts,
                staged,
            } => self.commit_end(pull, delivery(next), parts, staged),
        };
        match result {
            Ok(page) => Ok(page),
            Err(End::Reset(code, limit)) => Ok(Page::Reset { code, limit }),
            Err(End::Store(e)) => Err(e),
        }
    }

    /// Take the cut: the snapshot's version is read here and nowhere else.
    fn open(&mut self, pull: &Pull) -> Result<Page, End> {
        let (at, version) = self
            .engine
            .stream_open(pull.branch, core_scope(pull.scope))?;
        let push = Push::SnapshotBegin(SnapshotBegin {
            subscription: pull.subscription,
            message: pull.message,
            version: self.version(&version)?,
        });
        // What is known to be too large is refused before anything is sent.
        let first = self.content(pull, pull.message + 1, 0, &version, SnapshotNext::Start)?;
        let staged = push.staged_bytes();
        let part = first.as_ref().map_or(0, |(part, _)| part.staged_bytes());
        self.fits_snapshot(staged + part)?;
        let next = match first {
            Some(_) => SnapshotNext::Start,
            None => SnapshotNext::End,
        };
        let next = Cursor::Snapshot {
            at: position(at),
            next,
            part: 0,
            staged,
        };
        Ok(made(&push, next, None))
    }

    fn snapshot(
        &mut self,
        pull: &Pull,
        at: DeliveryPosition,
        next: SnapshotNext,
        part: u32,
        staged: u64,
    ) -> Result<Page, End> {
        let version = self.version_at(pull, at)?;
        if next != SnapshotNext::End
            && let Some((push, after)) = self.content(pull, pull.message, part, &version, next)?
        {
            let staged = staged + push.staged_bytes();
            self.fits_snapshot(staged)?;
            let next = Cursor::Snapshot {
                at: position(at),
                next: after,
                part: part + 1,
                staged,
            };
            return Ok(made(&push, next, None));
        }
        let fingerprint = digest(&version);
        let push = Push::SnapshotEnd(SnapshotEnd {
            subscription: pull.subscription,
            message: pull.message,
            parts: part,
            bytes: staged,
            cursor: self
                .binding
                .cursor(pull.branch, pull.scope, at, fingerprint),
            fingerprint,
        });
        Ok(made(&push, live(at), Some(at.number)))
    }

    /// One part of the snapshot at `version`, from `from`: as many units as
    /// fit, or `None` when nothing is left.
    fn content(
        &mut self,
        pull: &Pull,
        message: u64,
        part: u32,
        version: &Frontier,
        from: SnapshotNext,
    ) -> Result<Option<(Push<'static>, SnapshotNext)>, End> {
        // A fixed share, not the begin's length: a part is then the same
        // whether a run built it or a pull of its own.
        let room = match part {
            0 => pull.room.saturating_sub(BEGIN_ROOM),
            _ => pull.room,
        };
        let mut units = self.units.max(1);
        loop {
            // `version` is the scope's version already, from the cut or from
            // the delivery rows, so it is read as it is.
            let position = match from {
                SnapshotNext::Start => None,
                SnapshotNext::Tree(next) => Some(WidePosition::Tree { next }),
                SnapshotNext::Doc(doc, offset) => Some(WidePosition::Doc {
                    doc,
                    offset: usize::try_from(offset)
                        .map_err(|_| StoreError::StoreCorrupt("an offset past usize"))?,
                }),
                SnapshotNext::End => return Ok(None),
            };
            let limit = NonZeroUsize::new(units).expect("at least one unit");
            let scope = core_scope(pull.scope);
            let page =
                match self
                    .engine
                    .view_wide_page(pull.branch, version, scope, position, limit)
                {
                    Ok(page) => page,
                    Err(ReadError::Store(e)) => return Err(e.into()),
                    Err(_) => return Err(self.defect("a snapshot's version cannot be read")),
                };
            let next = match page.next {
                None => SnapshotNext::End,
                Some(WidePosition::Tree { next }) => SnapshotNext::Tree(next),
                Some(WidePosition::Doc { doc, offset }) => SnapshotNext::Doc(doc, offset as u64),
            };
            let Some(content) = page.parts.into_iter().next().and_then(snapshot_content) else {
                return Ok(None);
            };
            let push = Push::SnapshotPart(SnapshotPart {
                subscription: pull.subscription,
                message,
                part,
                content,
            });
            if Outgoing::Push(&push).encoded_len() <= room {
                return Ok(Some((push, next)));
            }
            if units == 1 {
                return Err(self.defect("one unit of a snapshot fits no push"));
            }
            units /= 2;
        }
    }

    /// One part of the commit after `at`, or its end.
    fn commit(
        &mut self,
        pull: &Pull,
        at: DeliveryPosition,
        offset: StreamOffset,
        part: u32,
        staged: u64,
    ) -> Result<Page, End> {
        // Core refuses early what could not be staged; the exact size is
        // judged below on what is sent.
        let limit = StreamLimit {
            changes: usize::try_from(self.snapshot_bytes / LEAST_CHANGE).unwrap_or(usize::MAX),
            text_bytes: self.snapshot_bytes,
        };
        let mut build = Part::new(pull, part);
        let step = self.engine.stream_page(
            pull.branch,
            core_scope(pull.scope),
            at,
            offset,
            limit,
            &mut |change| build.take(change),
        )?;
        let push = build.finish();
        match step {
            StreamStep::Tip => Ok(Page::Tip(at.number)),
            StreamStep::Invalid(_) | StreamStep::TooLarge => Err(EVICTED),
            // Only the host writes the offset.
            StreamStep::BadOffset => Err(self.defect("an offset core did not give")),
            StreamStep::Part(after) => {
                let Some(push) = push else {
                    return Err(self.defect("one piece of a commit fits no push"));
                };
                let staged = staged + push.staged_bytes();
                self.fits_commit(staged)?;
                let next = Cursor::Live {
                    at: position(at),
                    change: after.change as u64,
                    scalars: after.scalars,
                    part: part + 1,
                    staged,
                };
                Ok(made(&push, next, None))
            }
            StreamStep::Commit {
                position: after,
                version,
            } => match push {
                Some(push) => {
                    let staged = staged + push.staged_bytes();
                    // The end is judged before the last part goes, so that a
                    // reset comes before any of a commit read in one page.
                    self.end(pull, pull.message + 1, after, &version, part + 1, staged)?;
                    let next = Cursor::CommitEnd {
                        next: position(after),
                        parts: part + 1,
                        staged,
                    };
                    Ok(made(&push, next, None))
                }
                None => {
                    let push = self.end(pull, pull.message, after, &version, part, staged)?;
                    Ok(made(&push, live(after), Some(after.number)))
                }
            },
        }
    }

    fn commit_end(
        &mut self,
        pull: &Pull,
        next: DeliveryPosition,
        parts: u32,
        staged: u64,
    ) -> Result<Page, End> {
        let version = self
            .engine
            .stream_version(pull.branch, core_scope(pull.scope), next)?
            .map_err(|_| EVICTED)?;
        let push = self.end(pull, pull.message, next, &version, parts, staged)?;
        Ok(made(&push, live(next), Some(next.number)))
    }

    /// The `commit.end` of the commit that ends at `after`, within the limit.
    fn end(
        &mut self,
        pull: &Pull,
        message: u64,
        after: DeliveryPosition,
        version: &Frontier,
        parts: u32,
        staged: u64,
    ) -> Result<Push<'static>, End> {
        let push = Push::CommitEnd(CommitEnd {
            subscription: pull.subscription,
            message,
            parts,
            cursor: self
                .binding
                .cursor(pull.branch, pull.scope, after, digest(version)),
            version: self.version(version)?,
        });
        self.fits_commit(staged + push.staged_bytes())?;
        Ok(push)
    }

    fn version_at(&mut self, pull: &Pull, at: DeliveryPosition) -> Result<Frontier, End> {
        self.engine
            .stream_resume(pull.branch, core_scope(pull.scope), at)?
            .map_err(|_| EVICTED)
    }

    /// The wire form of a version, which takes a slot of the registry.
    fn version(&mut self, version: &Frontier) -> Result<wire::Version, End> {
        self.reads.version(version).map_err(|e| match e {
            read::Failure::Store(e) => e.into(),
            read::Failure::Refused(_) => End::Reset(ErrorCode::ResourceExhaustedVersions, None),
        })
    }

    fn fits_snapshot(&self, staged: u64) -> Result<(), End> {
        if staged > self.snapshot_bytes {
            let limit = Some(self.snapshot_bytes);
            return Err(End::Reset(ErrorCode::SnapshotTooLarge, limit));
        }
        Ok(())
    }

    /// A commit over the limit is reset as one the log no longer covers (W6).
    fn fits_commit(&self, staged: u64) -> Result<(), End> {
        if staged > self.snapshot_bytes {
            return Err(EVICTED);
        }
        Ok(())
    }

    /// The host's own fault. It ends this stream and no other, with the code
    /// whose remedy is a new snapshot.
    fn defect(&self, what: &'static str) -> End {
        if let Some(log) = self.log {
            log.event(Event::Stream(what));
        }
        EVICTED
    }
}

fn made(push: &Push<'_>, next: Cursor, installs: Option<u64>) -> Page {
    Page::Push {
        text: Outgoing::Push(push).to_json(),
        next,
        installs,
    }
}

/// A part of one scope's view; an empty one is not sent.
fn snapshot_content(part: WidePart) -> Option<SnapshotContent<'static>> {
    match part {
        WidePart::Tree(nodes) => (!nodes.is_empty())
            .then(|| SnapshotContent::Tree(nodes.into_iter().map(read::node_row).collect())),
        WidePart::Doc { content, .. } => (!content.text.is_empty()).then(|| {
            SnapshotContent::Text(TextSlice {
                text: content.text.into(),
                runs: content
                    .runs
                    .into_iter()
                    .map(|r| Run {
                        op: r.op,
                        offset: r.offset,
                        len: r.len,
                        author: r.author,
                    })
                    .collect(),
            })
        }),
    }
}

/// A `stream.part` being filled: the changes and the length of the message
/// they make, which is measured and never estimated.
struct Part {
    subscription: u32,
    message: u64,
    part: u32,
    tree: bool,
    room: usize,
    used: usize,
    text_changes: Vec<TextChange<'static>>,
    tree_changes: Vec<TreeChange<'static>>,
}

impl Part {
    fn new(pull: &Pull, part: u32) -> Self {
        let mut new = Self {
            subscription: pull.subscription,
            message: pull.message,
            part,
            tree: pull.scope == StreamScope::Tree,
            room: pull.room,
            used: 0,
            text_changes: Vec::new(),
            tree_changes: Vec::new(),
        };
        let empty = new.push(Vec::new(), Vec::new());
        new.used = Outgoing::Push(&empty).encoded_len();
        new
    }

    fn push(
        &self,
        text: Vec<TextChange<'static>>,
        tree: Vec<TreeChange<'static>>,
    ) -> Push<'static> {
        Push::StreamPart(StreamPart {
            subscription: self.subscription,
            message: self.message,
            part: self.part,
            content: if self.tree {
                ChangeContent::Tree(tree)
            } else {
                ChangeContent::Text(text)
            },
        })
    }

    /// The bytes left for one more change, after its comma.
    fn left(&self) -> usize {
        let comma = usize::from(!self.text_changes.is_empty() || !self.tree_changes.is_empty());
        self.room.saturating_sub(self.used + comma)
    }

    fn add(&mut self, bytes: usize) {
        let comma = usize::from(!self.text_changes.is_empty() || !self.tree_changes.is_empty());
        self.used += bytes + comma;
    }

    fn take(&mut self, change: StreamChange<'_>) -> Taken {
        match change {
            StreamChange::Insert { pos, run, text } => self.insert(pos, run, text),
            StreamChange::Delete { pos, len } => {
                let change = TextChange::Delete(DeletePayload { pos, len });
                let bytes = change.encoded_len();
                if bytes > self.left() {
                    return Taken::Nothing;
                }
                self.add(bytes);
                self.text_changes.push(change);
                Taken::All
            }
            StreamChange::Tree(change) => {
                let change = tree_change(change);
                let bytes = change.encoded_len();
                if bytes > self.left() {
                    return Taken::Nothing;
                }
                self.add(bytes);
                self.tree_changes.push(change);
                Taken::All
            }
        }
    }

    /// Core offers a long insert in pieces. One that goes on where the last
    /// stopped is joined to it, so that a part has one run and one envelope.
    fn insert(&mut self, pos: u32, run: deve_core::TextRun, text: &str) -> Taken {
        let joins = matches!(
            self.text_changes.last(),
            Some(TextChange::Insert(last))
                if last.op == run.op
                    && last.author == run.author
                    && last.offset + last.len == run.offset
                    && last.pos + last.len == pos
        );
        // The envelope of the change with the longest length this piece can
        // give it, so that the count of digits is never short.
        let (fixed, left) = if joins {
            let Some(TextChange::Insert(last)) = self.text_changes.last() else {
                unreachable!("just matched")
            };
            let grown = (last.len + run.len).encoded_len() - last.len.encoded_len();
            (grown, self.room.saturating_sub(self.used))
        } else {
            let empty = TextChange::Insert(InsertChange {
                pos,
                op: run.op,
                offset: run.offset,
                len: run.len,
                author: run.author,
                text: Cow::Borrowed(""),
            });
            (empty.encoded_len(), self.left())
        };
        let Some(budget) = left.checked_sub(fixed) else {
            return Taken::Nothing;
        };
        let (mut scalars, mut bytes, mut end) = (0, 0, 0);
        let mut buffer = [0; 4];
        for (i, c) in text.char_indices() {
            // Without the quotes around it.
            let width = c.encode_utf8(&mut buffer).encoded_len() - 2;
            if bytes + width > budget {
                break;
            }
            bytes += width;
            scalars += 1;
            end = i + c.len_utf8();
        }
        if scalars == 0 {
            return Taken::Nothing;
        }
        if joins {
            let Some(TextChange::Insert(last)) = self.text_changes.last_mut() else {
                unreachable!("just matched")
            };
            let grown = (last.len + scalars).encoded_len() - last.len.encoded_len();
            last.len += scalars;
            last.text.to_mut().push_str(&text[..end]);
            self.used += bytes + grown;
        } else {
            let change = TextChange::Insert(InsertChange {
                pos,
                op: run.op,
                offset: run.offset,
                len: scalars,
                author: run.author,
                text: Cow::Owned(text[..end].to_string()),
            });
            self.add(change.encoded_len());
            self.text_changes.push(change);
        }
        if scalars == run.len {
            Taken::All
        } else {
            Taken::Scalars(scalars)
        }
    }

    /// The push, unless nothing was taken.
    fn finish(mut self) -> Option<Push<'static>> {
        let text = std::mem::take(&mut self.text_changes);
        let tree = std::mem::take(&mut self.tree_changes);
        (!text.is_empty() || !tree.is_empty()).then(|| self.push(text, tree))
    }
}

fn tree_change(change: &CoreTreeChange) -> TreeChange<'static> {
    let node = change.before.as_ref().or(change.after.as_ref());
    let place = |node: &deve_core::Node| Placement {
        parent: node.parent,
        name: Cow::Owned(node.name.clone()),
    };
    TreeChange {
        id: change.id,
        kind: node.expect("a change has a placement").kind,
        before: change.before.as_ref().map(place),
        after: change.after.as_ref().map(place),
    }
}

#[cfg(test)]
mod tests;
