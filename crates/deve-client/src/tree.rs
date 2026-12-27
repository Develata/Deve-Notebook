//! One branch's tree on the shared connection. The shell owns its only
//! index. The driver hands off complete, ordered versions through a queue.
mod command;
mod submit;
mod view;
mod worker;
pub(crate) use command::Route;
pub use command::{TreeCommand, TreeEntry, TreeState};
pub(crate) use view::Frame;
pub(crate) use worker::{Commands, Due};

use crate::{
    ClientError,
    identity::Point,
    shell::{Activity, Hub, Inbox, Peer, Queue, Waiter},
};
use deve_editor::{Access, Code};
use deve_model::{
    BranchId, NodeId,
    wire::{Node, RequestId},
};
use std::{
    collections::{BTreeSet, VecDeque},
    path::PathBuf,
    sync::{Arc, Mutex},
    task::{Context, Poll},
    time::Duration,
};
use tokio::sync::{Notify, OwnedSemaphorePermit};

/// A tree version has already been installed when its event is returned.
/// Access can change during the opening, before the first snapshot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TreeEvent {
    /// Replace the entire view, including after a reset.
    Snapshot,
    /// A complete commit, with the IDs it touched. Can be empty.
    Changed(Vec<NodeId>),
    /// Current access on the shared connection.
    Access(Access),
    /// A durable open command. Also sent for each recovered open or held command.
    Given(Box<TreeEntry>),
    /// No more sends. It can still take effect.
    Abandoned(Box<TreeEntry>),
    /// Present the outcome, then acknowledge it with [Tree::shown].
    Ended(Box<TreeEntry>),
    /// A request is delayed. Its file and row are still live.
    Waiting {
        /// Request being recovered.
        id: RequestId,
        /// Reason for the pause.
        code: Code,
    },
    /// Local failure, separate from a recorded refusal. After an
    /// uncertain publication inspect the files before trying again.
    Failed {
        /// None when the inventory itself failed.
        id: Option<RequestId>,
        /// ClientIo or ClientPublicationUncertain.
        code: Code,
    },
    /// An unreadable file left in place.
    Unreadable(PathBuf),
    /// No more events. The last view stays readable.
    Closed(Code),
}

pub(crate) struct Port {
    pub id: u64,
    pub branch: BranchId,
    ready: Arc<Notify>,
    mail: Mutex<Mail>,
}

struct Mail {
    queue: Queue<Frame>,
    notices: VecDeque<TreeEvent>,
    peer: Option<Peer>,
    access: Access,
    slow: bool,
    activity: Activity,
    end: Option<Code>,
}

impl Mail {
    fn access(&self) -> Access {
        if self.slow {
            Access::Paused("SlowAnswer".into())
        } else {
            self.access.clone()
        }
    }

    fn tick(&mut self) {
        self.activity
            .tick(self.slow || matches!(self.access, Access::Paused(_)));
    }
}

impl Port {
    pub fn new(id: u64, branch: BranchId) -> Arc<Self> {
        Arc::new(Self {
            id,
            branch,
            ready: Arc::new(Notify::new()),
            mail: Mutex::new(Mail {
                queue: Queue::default(),
                notices: VecDeque::new(),
                peer: None,
                access: Access::Paused("Connecting".into()),
                slow: false,
                activity: Activity::default(),
                end: None,
            }),
        })
    }

    pub fn access(&self, peer: Option<Peer>, access: Access) {
        let mut mail = self.mail.lock().unwrap();
        let peer = peer.or(mail.peer);
        if (mail.access != access || mail.peer != peer) && mail.end.is_none() {
            mail.access = access;
            mail.peer = peer;
            mail.tick();
            drop(mail);
            self.ready.notify_one();
        }
    }

    pub fn slow(&self, slow: bool) {
        let mut mail = self.mail.lock().unwrap();
        mail.slow = slow;
        mail.tick();
        drop(mail);
        self.ready.notify_one();
    }

    pub fn active(&self) -> (Duration, bool) {
        let mut mail = self.mail.lock().unwrap();
        mail.tick();
        mail.activity.elapsed()
    }

    pub fn end(&self, code: Code) {
        self.mail.lock().unwrap().end.get_or_insert(code);
        self.ready.notify_one();
    }

    pub fn ended(&self) -> bool {
        self.mail.lock().unwrap().end.is_some()
    }
    pub fn full(&self) -> bool {
        self.mail.lock().unwrap().queue.full()
    }

    fn notice(&self, event: TreeEvent) {
        let mut mail = self.mail.lock().unwrap();
        if mail.end.is_some() {
            return;
        }
        if let TreeEvent::Waiting { id, .. } = &event {
            mail.notices
                .retain(|e| !matches!(e,TreeEvent::Waiting{id:other,..} if other==id));
        }
        mail.notices.push_back(event);
    }

    fn wake_notices(&self) {
        if !self.mail.lock().unwrap().notices.is_empty() {
            self.ready.notify_one();
        }
    }

    pub fn push(&self, frame: Frame) {
        let mut mail = self.mail.lock().unwrap();
        if mail.end.is_none() {
            mail.queue.push(frame);
            drop(mail);
            self.ready.notify_one();
        }
    }
}

/// The shell's tree for one branch. Until the first snapshot its view is
/// empty. ROOT and TRASH are implicit parents, never ordinary nodes.
pub struct Tree {
    hub: Arc<Hub>,
    port: Arc<Port>,
    place: Option<OwnedSemaphorePermit>,
    view: view::View,
    point: Option<Arc<Point>>,
    peer: Option<Peer>,
    access: Option<Access>,
    waiter: Waiter,
    presented: BTreeSet<RequestId>,
    ended: bool,
}

impl Inbox for Tree {
    type Event = TreeEvent;
    fn take_event(&mut self) -> Option<TreeEvent> {
        self.try_next()
    }
    fn waiter(&mut self) -> (&Arc<Notify>, &mut Waiter) {
        (&self.port.ready, &mut self.waiter)
    }
}

impl Tree {
    pub(crate) fn new(hub: Arc<Hub>, port: Arc<Port>, place: OwnedSemaphorePermit) -> Self {
        Self {
            hub,
            port,
            place: Some(place),
            view: view::View::default(),
            point: None,
            peer: None,
            access: None,
            waiter: None,
            presented: BTreeSet::new(),
            ended: false,
        }
    }

    /// The current placement of this ID. No path or name lookup.
    pub fn node(&self, id: NodeId) -> Option<&Node<'static>> {
        self.view.nodes.get(&id)
    }

    /// All placed nodes, including those below trash or an unplaced parent.
    pub fn nodes(&self) -> impl ExactSizeIterator<Item = &Node<'static>> {
        self.view.nodes.values()
    }

    /// Direct children. The shell chooses the display order. Names may repeat.
    pub fn children(&self, parent: NodeId) -> impl Iterator<Item = &Node<'static>> {
        self.view.children(parent)
    }

    /// Take one event and its exact version without waiting.
    pub fn try_next(&mut self) -> Option<TreeEvent> {
        if self.place.is_none() || self.ended {
            return None;
        }
        let mut mail = self.port.mail.lock().unwrap();
        let access = mail.access();
        if mail.end.is_none() && (self.access.as_ref() != Some(&access) || self.peer != mail.peer) {
            self.peer = mail.peer;
            self.access = Some(access.clone());
            return Some(TreeEvent::Access(access));
        }
        if let Some(event) = mail.notices.pop_front() {
            if let TreeEvent::Ended(entry) = &event {
                self.presented.insert(entry.id);
            }
            return Some(event);
        }
        if let Some(frame) = mail.queue.pop() {
            drop(mail);
            self.hub.wake.notify_one();
            match self.view.install(frame.body) {
                Ok(event) => {
                    self.point = Some(frame.point);
                    return Some(event);
                }
                Err(_) => {
                    self.port.end("ClientProtocol".into());
                    self.ended = true;
                    return Some(TreeEvent::Closed("ClientProtocol".into()));
                }
            }
        }
        let code = mail.end.clone()?;
        self.ended = true;
        Some(TreeEvent::Closed(code))
    }

    /// Register just the latest waker. Poll again on wake.
    pub fn poll_next(&mut self, cx: &mut Context<'_>) -> Poll<Option<TreeEvent>> {
        if self.place.is_none() || self.ended {
            return Poll::Ready(None);
        }
        self.poll_event(cx)
    }

    /// Wait for one event, or None after close.
    pub async fn next(&mut self) -> Option<TreeEvent> {
        std::future::poll_fn(|cx| self.poll_next(cx)).await
    }

    /// Release the stream without waiting on the host.
    pub async fn close(&mut self) -> Result<(), ClientError> {
        if self.place.is_some() {
            let result = self.commands().flush().await;
            self.retire();
            result?;
        }
        Ok(())
    }

    fn retire(&mut self) {
        if self.place.is_some() {
            self.hub.retire_tree(self.port.id);
            self.port.end("ClientClosed".into());
            self.place = None;
            self.hub.wake.notify_one();
        }
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        self.retire();
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::admission::with_given;
