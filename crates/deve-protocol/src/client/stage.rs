//! What a client holds of its streams: a snapshot or commit is staged, checked
//! as it arrives, and handed out only when it is whole.
use super::{Failure, check};
use deve_model::{
    json::{self, Incoming},
    wire::*,
};
use std::{
    borrow::Cow,
    collections::{BTreeMap, VecDeque},
    ops::Bound,
};

/// What became of a subscription, in the order the host sent it.
#[derive(Debug, Eq, PartialEq)]
pub enum Event {
    /// A whole snapshot or commit. Install it with its version's heads, then
    /// acknowledge it with [Client::installed](super::Client::installed).
    Installable(Installable),
    /// The subscription has ended: what was staged for it, ready and not taken
    /// included, is gone.
    Reset {
        /// Which subscription.
        subscription: u32,
        /// Why.
        code: ErrorCode,
        /// `snapshot_bytes`, with `SnapshotTooLarge`.
        limit: Option<u64>,
    },
}

/// A checked snapshot or commit.
#[derive(Debug, Eq, PartialEq)]
pub struct Installable {
    /// Which subscription.
    pub subscription: u32,
    /// Its end message.
    pub message: u64,
    /// The version after it. Over 64 heads come without them: page
    /// `frontier.heads` before installing. Until [Client::installed] no credit
    /// past `message` is returned, and nothing later of this subscription but
    /// its reset is offered.
    pub version: Version,
    /// The live cursor after it.
    pub cursor: Token,
    /// What to install.
    pub content: Content,
}

/// The parts, in the order they were sent.
#[derive(Debug, Eq, PartialEq)]
pub enum Content {
    /// The whole scope.
    Snapshot(Vec<SnapshotContent<'static>>),
    /// One commit's changes.
    Commit(Vec<ChangeContent<'static>>),
}

enum Building {
    Snapshot(Version, Vec<SnapshotContent<'static>>),
    Commit(Vec<ChangeContent<'static>>),
}

struct Stage {
    /// The scope is the tree, not a document.
    tree: bool,
    /// The last push that arrived.
    message: u64,
    /// `snapshot.begin` is still to come.
    opening: bool,
    building: Option<Building>,
    staged: u64,
    /// The last `snapshot.begin` or part staged, whose credit is owed: a
    /// begin is consumed as a part is (S2 §5.4), and the first part may need
    /// the room it takes.
    part: u64,
    acked: u64,
    /// The end of an uninstalled version that came without heads. Until it is
    /// installed, what follows is kept as it came, and none of its credit goes
    /// back.
    wide: Option<u64>,
    held: VecDeque<Box<str>>,
    held_bytes: usize,
    /// The window the host granted, which bounds what is kept.
    window: u32,
    /// Reset, and its reset not yet taken: it holds nothing but its place
    /// among the subscriptions.
    ended: bool,
}

// The fixed charge of a snapshot or commit holds what this client keeps of
// one apart from its entries: the stage, the event and a live cursor.
#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<Stage>() + size_of::<Event>() + 219 <= STAGED_FIXED_BYTES as usize);

#[derive(Default)]
pub(super) struct Streams {
    last: u32,
    open: BTreeMap<u32, Stage>,
    events: VecDeque<Event>,
}

impl Streams {
    /// A subscription the host just granted.
    pub(super) fn add(
        &mut self,
        id: u32,
        snapshot: bool,
        tree: bool,
        window: u32,
    ) -> Result<(), Failure> {
        if id <= self.last {
            return Err(Failure::Protocol);
        }
        self.last = id;
        let stage = Stage {
            tree,
            message: 0,
            opening: snapshot,
            building: None,
            staged: 0,
            part: 0,
            acked: 0,
            wide: None,
            held: VecDeque::new(),
            held_bytes: 0,
            window,
            ended: false,
        };
        self.open.insert(id, stage);
        Ok(())
    }

    /// The subscription was closed: forget it and what it had ready.
    pub(super) fn remove(&mut self, id: u32) {
        self.open.remove(&id);
        self.events.retain(|e| match e {
            Event::Installable(i) => i.subscription != id,
            Event::Reset { subscription, .. } => *subscription != id,
        });
        self.events.shrink_to_fit();
    }

    pub(super) fn event(&mut self) -> Option<Event> {
        let event = self.events.pop_front()?;
        if let Event::Reset { subscription, .. } = event {
            self.open.remove(&subscription);
        }
        Some(event)
    }

    /// The end of the first snapshot or commit of `id` that the application
    /// still owes: one that is ready and not taken, or a version without heads
    /// that is not installed. No acknowledgement passes it.
    pub(super) fn owed_end(&self, id: u32) -> Option<u64> {
        let untaken = self.events.iter().find_map(|e| match e {
            Event::Installable(i) if i.subscription == id => Some(i.message),
            _ => None,
        });
        let held = self.open.get(&id).and_then(|s| s.wide);
        untaken.into_iter().chain(held).min()
    }

    /// The subscriptions that count against the limit: those open, and those
    /// ended whose reset has not been taken.
    pub(super) fn count(&self) -> usize {
        self.open.len()
    }

    /// The next part credit to give back among the subscriptions after
    /// `after`: subscription and message. One whose part lies past what the
    /// application still owes is owed nothing yet.
    pub(super) fn owed(&self, after: u32) -> Option<(u32, u64)> {
        self.open
            .range((Bound::Excluded(after), Bound::Unbounded))
            .filter(|(_, s)| s.part > s.acked)
            .find(|&(&id, s)| self.owed_end(id).is_none_or(|end| s.part <= end))
            .map(|(&id, s)| (id, s.part))
    }

    /// The host took an acknowledgement up to `message`. `installed` is an
    /// end now installed: if it is the held one, what was kept is staged, up to
    /// the next version without heads.
    pub(super) fn acked(
        &mut self,
        id: u32,
        message: u64,
        installed: Option<u64>,
        limit: u64,
    ) -> Result<(), Failure> {
        let Some(s) = self.open.get_mut(&id) else {
            return Ok(());
        };
        s.acked = s.acked.max(message);
        if installed.is_some_and(|end| s.wide.is_some_and(|w| w <= end)) {
            s.wide = None;
        }
        while s.wide.is_none()
            && let Some(text) = s.held.pop_front()
        {
            s.held_bytes -= text.len();
            let Ok(Incoming::Push(push)) = json::incoming(&text) else {
                return Err(Failure::Protocol);
            };
            apply(s, &mut self.events, id, push, limit)?;
        }
        Ok(())
    }

    /// Take one push, which came as `text`. `limit` is the host's
    /// `snapshot_bytes`.
    pub(super) fn push(&mut self, push: Push<'_>, text: &str, limit: u64) -> Result<(), Failure> {
        let (id, message) = address(&push);
        let s = self.open.get_mut(&id).filter(|s| !s.ended);
        let s = s.ok_or(Failure::Protocol)?;
        if Some(message) != s.message.checked_add(1) {
            return Err(Failure::Protocol);
        }
        s.message = message;
        if let Push::StreamReset(r) = push {
            s.ended = true;
            s.building = None;
            s.held = VecDeque::new();
            s.held_bytes = 0;
            s.wide = None;
            // No credit is owed for a subscription that is over.
            s.part = s.acked;
            self.events
                .retain(|e| !matches!(e, Event::Installable(i) if i.subscription == id));
            // The room of what was dropped goes with it.
            self.events.shrink_to_fit();
            self.events.push_back(Event::Reset {
                subscription: id,
                code: r.code,
                limit: r.detail.limit,
            });
            return Ok(());
        }
        if s.wide.is_some() {
            // All of it is unacknowledged, so a host within the window is
            // within this bound.
            s.held_bytes += text.len();
            if s.held_bytes > s.window as usize {
                return Err(Failure::Protocol);
            }
            s.held.push_back(text.into());
            return Ok(());
        }
        apply(s, &mut self.events, id, push, limit)
    }
}

/// Stage one push of a subscription that holds nothing.
fn apply(
    s: &mut Stage,
    events: &mut VecDeque<Event>,
    id: u32,
    push: Push<'_>,
    limit: u64,
) -> Result<(), Failure> {
    let (_, message) = address(&push);
    s.staged = s.staged.saturating_add(push.staged_bytes());
    if s.staged > limit {
        return Err(Failure::Protocol);
    }
    let done = match push {
        Push::SnapshotBegin(p) => {
            if !s.opening || s.building.is_some() || !check::version(&p.version) {
                return Err(Failure::Protocol);
            }
            s.building = Some(Building::Snapshot(p.version, Vec::new()));
            s.part = message;
            None
        }
        Push::SnapshotPart(p) => {
            let Some(Building::Snapshot(_, parts)) = &mut s.building else {
                return Err(Failure::Protocol);
            };
            if p.part as usize != parts.len() {
                return Err(Failure::Protocol);
            }
            parts.push(snapshot_content(p.content, s.tree)?);
            s.part = message;
            None
        }
        Push::SnapshotEnd(p) => {
            let Some(Building::Snapshot(version, mut parts)) = s.building.take() else {
                return Err(Failure::Protocol);
            };
            if p.parts as usize != parts.len()
                || p.bytes != s.staged
                || p.fingerprint != version.fingerprint
            {
                return Err(Failure::Protocol);
            }
            parts.shrink_to_fit();
            s.opening = false;
            Some((version, p.cursor, Content::Snapshot(parts)))
        }
        Push::StreamPart(p) => {
            if s.opening {
                return Err(Failure::Protocol);
            }
            let building = s
                .building
                .get_or_insert_with(|| Building::Commit(Vec::new()));
            let Building::Commit(parts) = building else {
                return Err(Failure::Protocol);
            };
            if p.part as usize != parts.len() {
                return Err(Failure::Protocol);
            }
            parts.push(change_content(p.content, s.tree)?);
            s.part = message;
            None
        }
        Push::CommitEnd(p) => {
            let mut parts = match s.building.take() {
                None => Vec::new(),
                Some(Building::Commit(parts)) => parts,
                Some(Building::Snapshot(..)) => return Err(Failure::Protocol),
            };
            if s.opening || p.parts as usize != parts.len() || !check::version(&p.version) {
                return Err(Failure::Protocol);
            }
            parts.shrink_to_fit();
            Some((p.version, p.cursor, Content::Commit(parts)))
        }
        Push::StreamReset(_) => unreachable!("handled on arrival"),
    };
    if let Some((version, cursor, content)) = done {
        s.staged = 0;
        if version.heads.is_none() {
            s.wide = Some(message);
        }
        events.push_back(Event::Installable(Installable {
            subscription: id,
            message,
            version,
            cursor,
            content,
        }));
    }
    Ok(())
}

fn address(push: &Push<'_>) -> (u32, u64) {
    match push {
        Push::SnapshotBegin(p) => (p.subscription, p.message),
        Push::SnapshotPart(p) => (p.subscription, p.message),
        Push::SnapshotEnd(p) => (p.subscription, p.message),
        Push::StreamPart(p) => (p.subscription, p.message),
        Push::CommitEnd(p) => (p.subscription, p.message),
        Push::StreamReset(p) => (p.subscription, p.message),
    }
}

/// An owned copy without spare capacity, as the staged charge assumes.
fn text(value: Cow<'_, str>) -> Cow<'static, str> {
    let mut owned = value.into_owned();
    owned.shrink_to_fit();
    Cow::Owned(owned)
}

fn exact<T, U>(items: Vec<T>, convert: impl FnMut(T) -> U) -> Vec<U> {
    let mut out = Vec::with_capacity(items.len());
    out.extend(items.into_iter().map(convert));
    out
}

fn scalars(text: &str) -> u64 {
    text.chars().count() as u64
}

/// A part has content, of the stream's kind.
fn snapshot_content(
    content: SnapshotContent<'_>,
    tree: bool,
) -> Result<SnapshotContent<'static>, Failure> {
    let fits = match &content {
        SnapshotContent::Tree(nodes) => tree && !nodes.is_empty(),
        SnapshotContent::Text(t) => !tree && !t.text.is_empty(),
    };
    if !fits {
        return Err(Failure::Protocol);
    }
    Ok(match content {
        SnapshotContent::Tree(nodes) => SnapshotContent::Tree(exact(nodes, |n| Node {
            id: n.id,
            parent: n.parent,
            name: text(n.name),
            kind: n.kind,
        })),
        SnapshotContent::Text(t) => {
            if t.runs.iter().map(|r| u64::from(r.len)).sum::<u64>() != scalars(&t.text) {
                return Err(Failure::Protocol);
            }
            SnapshotContent::Text(TextSlice {
                text: text(t.text),
                runs: exact(t.runs, |r| r),
            })
        }
    })
}

fn change_content(
    content: ChangeContent<'_>,
    tree: bool,
) -> Result<ChangeContent<'static>, Failure> {
    let fits = match &content {
        ChangeContent::Text(changes) => !tree && !changes.is_empty(),
        ChangeContent::Tree(changes) => tree && !changes.is_empty(),
    };
    if !fits {
        return Err(Failure::Protocol);
    }
    let place = |p: Placement<'_>| Placement {
        parent: p.parent,
        name: text(p.name),
    };
    Ok(match content {
        ChangeContent::Text(changes) => {
            let short = |c: &TextChange<'_>| matches!(c, TextChange::Insert(i) if u64::from(i.len) != scalars(&i.text));
            if changes.iter().any(short) {
                return Err(Failure::Protocol);
            }
            ChangeContent::Text(exact(changes, |c| match c {
                TextChange::Insert(i) => TextChange::Insert(InsertChange {
                    pos: i.pos,
                    op: i.op,
                    offset: i.offset,
                    len: i.len,
                    author: i.author,
                    text: text(i.text),
                }),
                TextChange::Delete(d) => TextChange::Delete(d),
            }))
        }
        ChangeContent::Tree(changes) => ChangeContent::Tree(exact(changes, |c| TreeChange {
            id: c.id,
            kind: c.kind,
            before: c.before.map(place),
            after: c.after.map(place),
        })),
    })
}
