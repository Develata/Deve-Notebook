//! Subscriptions of one connection: numbering, credit, acknowledgements and
//! what each stream asks the host for next. No content passes through here but
//! the pushes that are about to go, one message of them at most, and a
//! `stream.reset` that ends their run.
//!
//! A paused stream holds its scope, its cursor, its counters and the sizes of
//! what is not yet acknowledged (S2 §5.4). A push that does not fit the credit
//! is dropped and only its size is kept, so the host reads it again later.
use crate::limits::HostLimits;
use deve_model::{
    BranchId,
    json::{Encode, Outgoing},
    wire::*,
};
use std::collections::VecDeque;

/// A place in the delivery log, as a live cursor names it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Position {
    /// Numbering generation.
    pub generation: [u8; 16],
    /// Last applied commit.
    pub number: u64,
    /// Fingerprint of that prefix.
    pub prefix: [u8; 32],
}

/// Where the content of a snapshot goes on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SnapshotNext {
    /// Nothing sent yet.
    Start,
    /// The tree, from this node.
    Tree(deve_model::NodeId),
    /// A document's text, from this scalar.
    Doc(deve_model::DocId, u64),
    /// All content sent.
    End,
}

/// The next push of a stream, as bounded state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cursor {
    /// `snapshot.begin`, which takes the cut.
    Open,
    /// A `snapshot.part` or the `snapshot.end` at this cut.
    Snapshot {
        /// The cut.
        at: Position,
        /// What is left of it.
        next: SnapshotNext,
        /// Parts sent.
        part: u32,
        /// Staged size so far.
        staged: u64,
    },
    /// The commit after `at`.
    Live {
        /// The last commit installed or being sent.
        at: Position,
        /// Next change of the commit after it.
        change: u64,
        /// Scalars of that change already sent.
        scalars: u32,
        /// Parts of that commit sent.
        part: u32,
        /// Its staged size so far.
        staged: u64,
    },
    /// The `commit.end` of the commit whose parts were sent.
    CommitEnd {
        /// The position after that commit.
        next: Position,
        /// Parts sent.
        parts: u32,
        /// Staged size so far.
        staged: u64,
    },
}

/// A run of pushes of one stream, which the host is asked to build: the push at
/// `cursor`, and those that follow it while `pushes` and `bytes` allow.
#[derive(Clone, Copy, Debug)]
pub struct Pull {
    /// Which subscription.
    pub subscription: u32,
    /// Its branch.
    pub branch: BranchId,
    /// Its scope: the tree or one document.
    pub scope: StreamScope,
    /// What to build.
    pub cursor: Cursor,
    /// The number the first push will carry; the others follow it.
    pub message: u64,
    /// The most bytes one push may take: a message, or the window if smaller.
    pub room: usize,
    /// The most pushes of the run.
    pub pushes: u32,
    /// The most bytes the run may take with more than one push: the credit, or
    /// a message if smaller. The first push is bounded by `room` alone.
    pub bytes: usize,
}

/// The scopes a stream may have.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StreamScope {
    /// The tree.
    Tree,
    /// One document.
    Doc(deve_model::DocId),
}

impl StreamScope {
    fn of(scope: &Scope) -> Option<Self> {
        match scope {
            Scope::Tree => Some(Self::Tree),
            Scope::Doc(doc) => Some(Self::Doc(*doc)),
            Scope::Docs(_) | Scope::Repository => None,
        }
    }
}

/// What the host found for a [Pull].
#[derive(Debug)]
pub enum Page {
    /// A push, encoded, and where the stream stands once it is sent.
    Push {
        /// The whole message.
        text: String,
        /// The next cursor.
        next: Cursor,
        /// The commit this push installs, for `snapshot.end` and `commit.end`.
        installs: Option<u64>,
    },
    /// The stream stands at the last commit, this one.
    Tip(u64),
    /// The stream ends with this `stream.reset`.
    Reset {
        /// A code whose "Carried as" has `reset`.
        code: ErrorCode,
        /// `snapshot_bytes`, with `SnapshotTooLarge`.
        limit: Option<u64>,
    },
}

/// A sent push the client has not acknowledged. Its number follows from its
/// place: they are sent in order and leave from the front.
struct Sent {
    bytes: u32,
    /// A `snapshot.end` or `commit.end`.
    installs: bool,
}

struct Stream {
    id: u32,
    branch: BranchId,
    scope: StreamScope,
    window: u32,
    sent: u64,
    consumed: u64,
    unacked: VecDeque<Sent>,
    in_flight: u64,
    /// The commits this subscription can have installed, up to `consumed`.
    installed: Option<(u64, u64)>,
    /// The commit the first unacknowledged end installs; ends follow commit
    /// by commit.
    next_install: Option<u64>,
    cursor: Cursor,
    /// Credit needed before asking again: the size of a push that did not fit.
    need: u64,
    /// The last commit's number when the stream was last found there.
    caught_up: Option<u64>,
}

impl Stream {
    fn credit(&self) -> u64 {
        u64::from(self.window).saturating_sub(self.in_flight)
    }
    fn snapshotting(&self) -> bool {
        matches!(self.cursor, Cursor::Open | Cursor::Snapshot { .. })
    }
    /// The message number of the oldest unacknowledged push.
    fn unacked_from(&self) -> u64 {
        self.sent - self.unacked.len() as u64 + 1
    }
    fn install(&mut self, commit: u64) {
        let low = self.installed.map_or(commit, |(low, _)| low);
        self.installed = Some((low, commit));
    }
}

// What `HostLimits::reservation_bytes` counts for a subscription.
#[cfg(target_pointer_width = "64")]
const _: () =
    assert!(size_of::<Sent>() == 8 && size_of::<Stream>() <= 320 && size_of::<Page>() <= 192);

/// The subscriptions of one connection.
#[derive(Default)]
pub(super) struct Streams {
    list: Vec<Stream>,
    /// The last number handed out.
    last: u32,
    /// The stream whose page the host is building.
    pulling: Option<u32>,
    /// The pushes waiting for the transport, and whose each is.
    out: VecDeque<(u32, String)>,
    /// A run's `stream.reset`, which goes after the queue and does not count
    /// against its bounds. It ends the run, and none is asked for while it
    /// waits, so there is one at most.
    ended: Option<(u32, String)>,
    /// The stream holding the one snapshot slot.
    snapshot: Option<u32>,
    /// Where the round robin goes on.
    turn: usize,
    /// The last commit's number, as last told.
    tip: u64,
}

impl Streams {
    /// What waits for the transport never starts. The subscriptions stand:
    /// the connection is closed next.
    pub(super) fn drop_queued(&mut self) {
        self.out.clear();
        self.ended = None;
    }

    pub(super) fn tip(&mut self, number: u64) {
        self.tip = self.tip.max(number);
    }

    /// Limits of `stream.open` and `stream.resume`; the granted window.
    pub(super) fn admit(&self, limits: &HostLimits, window: u32) -> Result<u32, Error<'static>> {
        let window = window.min(limits.window_max_bytes);
        let total: u64 = self.list.iter().map(|s| u64::from(s.window)).sum();
        if self.last == u32::MAX
            || self.list.len() >= limits.subscriptions as usize
            || total + u64::from(window) > limits.window_total_bytes
        {
            return Err(Error::ResourceExhaustedSubscriptions(Empty {}));
        }
        Ok(window)
    }

    /// Add an admitted subscription. `from` is the position a resume starts at.
    pub(super) fn add(
        &mut self,
        branch: BranchId,
        scope: &Scope,
        window: u32,
        from: Option<Position>,
    ) -> u32 {
        self.last += 1;
        self.list.push(Stream {
            id: self.last,
            branch,
            scope: StreamScope::of(scope).expect("the codec refuses a wide scope"),
            window,
            sent: 0,
            consumed: 0,
            unacked: VecDeque::new(),
            in_flight: 0,
            installed: from.map(|at| (at.number, at.number)),
            next_install: from.map(|at| at.number + 1),
            cursor: match from {
                None => Cursor::Open,
                Some(at) => Cursor::Live {
                    at,
                    change: 0,
                    scalars: 0,
                    part: 0,
                    staged: 0,
                },
            },
            need: 1,
            caught_up: None,
        });
        self.last
    }

    fn position(&self, id: u32) -> Option<usize> {
        self.list.iter().position(|s| s.id == id)
    }

    /// A number this connection never had is refused; an ended one is not.
    fn get(&self, id: u32) -> Result<(), Error<'static>> {
        if id == 0 || id > self.last {
            return Err(Error::InvalidParams(InvalidParamsDetail {
                field: "subscription".into(),
                rule: ParamRule::Value,
            }));
        }
        Ok(())
    }

    /// `stream.ack`. `applied` reads the commit a cursor names, when it is a
    /// live cursor of the given branch and scope. The checks are in the order
    /// of the wire document: sent, token, installable.
    pub(super) fn ack(
        &mut self,
        id: u32,
        consumed: u64,
        applied: Option<impl FnOnce(BranchId, StreamScope) -> Option<u64>>,
    ) -> Result<(), Error<'static>> {
        self.get(id)?;
        let Some(i) = self.position(id) else {
            return Ok(());
        };
        // What still waits in a run is not sent yet.
        let waiting = self.out.iter().filter(|(owner, _)| *owner == id).count();
        let s = &mut self.list[i];
        let sent = s.sent - waiting as u64;
        let ahead = || Error::InvalidAck(LastSent { sent });
        if consumed > sent {
            return Err(ahead());
        }
        let consumed = consumed.max(s.consumed);
        if let Some(read) = applied {
            let n = read(s.branch, s.scope).ok_or_else(|| {
                Error::InvalidParams(InvalidParamsDetail {
                    field: "applied_cursor".into(),
                    rule: ParamRule::Token,
                })
            })?;
            let mut range = s.installed;
            let ends = (s.unacked_from()..)
                .zip(&s.unacked)
                .take_while(|(message, _)| *message <= consumed)
                .filter(|(_, sent)| sent.installs)
                .count() as u64;
            if let Some(commit) = s.next_install
                && ends > 0
            {
                let last = commit + ends - 1;
                range = Some((range.map_or(commit, |(low, _)| low), last));
            }
            if !range.is_some_and(|(low, high)| (low..=high).contains(&n)) {
                return Err(ahead());
            }
        }
        s.consumed = consumed;
        while !s.unacked.is_empty() && s.unacked_from() <= consumed {
            let sent = s.unacked.pop_front().expect("not empty");
            s.in_flight -= u64::from(sent.bytes);
            if sent.installs {
                let commit = s.next_install.expect("set when the first end was sent");
                s.next_install = Some(commit + 1);
                s.install(commit);
            }
        }
        Ok(())
    }

    /// `stream.close`: drop what is still queued and forget the subscription.
    pub(super) fn close(&mut self, id: u32) -> Result<(), Error<'static>> {
        self.get(id)?;
        self.out.retain(|(owner, _)| *owner != id);
        self.ended.take_if(|(owner, _)| *owner == id);
        self.end(id);
        Ok(())
    }

    fn end(&mut self, id: u32) {
        if let Some(i) = self.position(id) {
            self.list.remove(i);
            // The round goes on at the same stream.
            if i < self.turn {
                self.turn -= 1;
            }
        }
        if self.snapshot == Some(id) {
            self.snapshot = None;
        }
    }

    /// The next run to ask for, if the last one has been dealt with and a
    /// stream has credit and something to send.
    pub(super) fn next_pull(&mut self, limits: &HostLimits) -> Option<Pull> {
        if self.pulling.is_some() || !self.out.is_empty() || self.ended.is_some() {
            return None;
        }
        // The slot goes to the earliest subscription that waits for it.
        if self.snapshot.is_none() {
            self.snapshot = self.list.iter().find(|s| s.snapshotting()).map(|s| s.id);
        }
        let count = self.list.len();
        for offset in 0..count {
            let i = (self.turn + offset) % count;
            let s = &self.list[i];
            let waits_for_slot = s.snapshotting() && self.snapshot != Some(s.id);
            let caught_up = s.caught_up.is_some_and(|n| n >= self.tip);
            if waits_for_slot || caught_up || s.credit() < s.need {
                continue;
            }
            self.turn = i + 1;
            self.pulling = Some(s.id);
            return Some(Pull {
                subscription: s.id,
                branch: s.branch,
                scope: s.scope,
                cursor: s.cursor,
                message: s.sent + 1,
                room: (limits.wire.message_bytes.min(s.window)) as usize,
                pushes: limits.run_pushes,
                bytes: s.credit().min(limits.wire.message_bytes.into()) as usize,
            });
        }
        None
    }

    /// Take the host's run, page by page as far as it can be taken. What is
    /// not taken is asked for again. The subscription may have ended meanwhile.
    pub(super) fn pages(
        &mut self,
        id: u32,
        pages: impl IntoIterator<Item = Page>,
        limits: &HostLimits,
    ) {
        if self.pulling == Some(id) {
            self.pulling = None;
        }
        for page in pages {
            if !self.page(id, page, limits) {
                break;
            }
        }
    }

    /// One page of a run. `false` ends the run.
    fn page(&mut self, id: u32, page: Page, limits: &HostLimits) -> bool {
        let Some(i) = self.position(id) else {
            return false;
        };
        let queued: usize = self.out.iter().map(|(_, text)| text.len()).sum();
        let s = &mut self.list[i];
        match page {
            Page::Tip(number) => s.caught_up = Some(number),
            Page::Reset { code, limit } => self.reset(id, code, limit),
            Page::Push {
                text,
                next,
                installs,
            } => {
                let bytes = text.len() as u64;
                if bytes > u64::from(s.window.min(limits.wire.message_bytes)) {
                    // No window this host grants by default is that small: the
                    // push can never go, so the stream cannot go on.
                    self.reset(id, ErrorCode::CursorInvalidEvicted, None);
                } else if bytes > s.credit() {
                    s.need = bytes;
                } else if self.out.len() < limits.run_pushes as usize
                    // The queue's bound, whatever the host has built.
                    && queued + text.len() <= limits.wire.message_bytes as usize
                {
                    s.sent += 1;
                    s.in_flight += bytes;
                    s.unacked.push_back(Sent {
                        bytes: text.len() as u32,
                        installs: installs.is_some(),
                    });
                    if let Some(commit) = installs {
                        s.next_install.get_or_insert(commit);
                    }
                    let done = !matches!(next, Cursor::Open | Cursor::Snapshot { .. });
                    s.cursor = next;
                    s.need = 1;
                    s.caught_up = None;
                    if done && self.snapshot == Some(id) {
                        self.snapshot = None;
                    }
                    self.out.push_back((id, text));
                    return true;
                }
            }
        }
        false
    }

    /// The last push of a subscription. It needs no credit.
    fn reset(&mut self, id: u32, code: ErrorCode, limit: Option<u64>) {
        let Some(i) = self.position(id) else {
            return;
        };
        let push = Push::StreamReset(StreamReset {
            subscription: id,
            message: self.list[i].sent + 1,
            code,
            detail: SnapshotLimit { limit },
        });
        let text = Outgoing::Push(&push).to_json();
        self.end(id);
        // Behind the pushes of its run, which are numbered before it.
        self.ended = Some((id, text));
    }

    /// Hand the next waiting push to the transport.
    pub(super) fn take(&mut self) -> Option<String> {
        let next = self.out.pop_front().or_else(|| self.ended.take());
        next.map(|(_, text)| text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The queue's bounds hold when a run ends in a reset behind a full queue.
    #[test]
    fn a_reset_is_not_counted_into_a_full_queue() {
        let limits = HostLimits {
            run_pushes: 1,
            ..HostLimits::default()
        };
        let message = limits.wire.message_bytes;
        let mut streams = Streams::default();
        for _ in 0..2 {
            let mut open = |from| streams.add(BranchId::MAIN, &Scope::Tree, message, from);
            open(Some(Position {
                generation: [0; 16],
                number: 0,
                prefix: [0; 32],
            }));
        }
        let pull = streams.next_pull(&limits).expect("a run");
        let full = Page::Push {
            text: "x".repeat(message as usize),
            next: pull.cursor,
            installs: None,
        };
        let reset = Page::Reset {
            code: ErrorCode::CursorInvalidEvicted,
            limit: None,
        };
        streams.pages(1, [full, reset], &limits);
        let queued: usize = streams.out.iter().map(|(_, text)| text.len()).sum();
        assert_eq!((streams.out.len(), queued), (1, message as usize));
        // The reset follows its run, and nothing is asked for before it has.
        assert!(streams.next_pull(&limits).is_none());
        assert_eq!(streams.take().map(|t| t.len()), Some(message as usize));
        assert!(streams.next_pull(&limits).is_none());
        assert!(streams.take().is_some_and(|t| t.contains("stream.reset")));
        assert_eq!(streams.next_pull(&limits).map(|p| p.subscription), Some(2));
        // A close drops a reset that still waits, as it drops what is queued.
        streams.pages(
            2,
            [Page::Reset {
                code: ErrorCode::CursorInvalidEvicted,
                limit: None,
            }],
            &limits,
        );
        assert!(streams.close(2).is_ok());
        assert!(streams.take().is_none());
    }
}
