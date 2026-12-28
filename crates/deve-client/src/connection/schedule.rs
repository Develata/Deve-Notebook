//! A turn advances at most one command, page, subscription or install.
//! Empty windows release all stream state. Frozen requests stay charged.
use super::{
    commands::TreeWork,
    socket::{Lost, Round, Socket},
    stream::{Endpoint, Stream},
    write::Open,
};
use crate::{
    Driver,
    shell::{Hub, Peer},
};
use deve_editor::Access;
use deve_model::wire::*;
use deve_protocol::client::{Event, Failure};
use std::collections::VecDeque;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    time::Instant,
};

struct Lane {
    id: u64,
    live: Option<Box<Stream>>,
    retired: Option<u32>,
    writes: VecDeque<Open>,
}

impl Lane {
    fn busy(&self) -> bool {
        self.live.is_some() || self.writes.iter().any(|w| !w.held())
    }

    fn close(&mut self) -> Option<u32> {
        self.retired
            .take()
            .or_else(|| self.live.as_mut()?.closing.take())
    }

    fn refresh(&mut self, peer: Peer) {
        // Retire a deadline at inspection, never between inspecting
        // the request and arming event_or's wakeup.
        let now = Instant::now();
        for write in &mut self.writes {
            write.retry.take_if(|at| *at <= now);
        }
        let Some(doc) = &mut self.live else { return };
        let current = doc.port.document().and_then(crate::shell::Port::request);
        let reason = self
            .writes
            .iter()
            .find(|w| Some(w.item.work.edit) == current)
            .and_then(|w| w.paused.clone());
        doc.access(peer, reason);
        doc.update();
        if doc.port.ended() {
            self.retired = doc.subscription.or(doc.closing);
            self.live = None;
        }
    }

    fn until(&self) -> Option<Instant> {
        self.writes
            .iter()
            .filter_map(|w| w.retry)
            .chain(self.live.as_ref().and_then(|d| d.until()))
            .min()
    }

    async fn turn<S: AsyncRead + AsyncWrite + Unpin>(
        &mut self,
        d: &Driver,
        socket: &mut Socket<S>,
        upload: &mut Option<RequestId>,
    ) -> Round<bool> {
        if let Some(i) = self.writes.iter().position(|w| w.ready(*upload)) {
            // Earlier requests that were given up can be blocked, or
            // waiting for a retry. They must not hold a later edit back.
            let edit = self.writes[i].item.work.edit;
            let result = match self.writes[i].turn(socket, d, upload).await {
                Ok(None) => return Ok(true),
                Ok(Some(result)) => {
                    let work = self.writes.remove(i).unwrap().item.work;
                    d.hub.orders.lock().unwrap().settle(work);
                    result
                }
                Err(Lost::Contradiction) => {
                    if *upload == Some(self.writes[i].item.work.ticket.id) {
                        *upload = None;
                    }
                    self.writes[i].invalidate()
                }
                Err(lost) => return Err(lost),
            };
            if let Some(doc) = &mut self.live {
                doc.settled(edit, result);
            }
            return Ok(true);
        }
        if let Some(doc) = &mut self.live {
            if doc.subscription.is_none() && self.writes.iter().any(Open::status_first) {
                return Ok(false);
            }
            return doc.turn(&d.hub, socket).await;
        }
        Ok(false)
    }
}

#[derive(Default)]
pub(crate) struct Deck {
    lanes: VecDeque<Lane>,
    tree: TreeWork,
    upload: Option<RequestId>,
    pub up: Option<Instant>,
}

impl Deck {
    fn lane(&mut self, id: u64) -> &mut Lane {
        let pos = self
            .lanes
            .iter()
            .position(|l| l.id == id)
            .unwrap_or_else(|| {
                self.lanes.push_back(Lane {
                    id,
                    live: None,
                    retired: None,
                    writes: VecDeque::new(),
                });
                self.lanes.len() - 1
            });
        &mut self.lanes[pos]
    }

    pub fn collect(&mut self, hub: &Hub, peer: Option<Peer>) -> bool {
        for port in hub.live() {
            if !port.ended() {
                self.lane(port.id)
                    .live
                    .get_or_insert_with(|| Box::new(Stream::new(port)));
            }
        }
        if let Some(port) = hub.tree()
            && !port.ended()
        {
            self.lane(port.id)
                .live
                .get_or_insert_with(|| Box::new(Stream::open(Endpoint::Tree(port))));
        }
        let mut ready = std::mem::take(&mut hub.orders.lock().unwrap().ready);
        // At most one waiter per window. Encode outside the queue lock.
        for _ in 0..crate::shell::WINDOWS {
            let Some(item) = hub.orders.lock().unwrap().next() else {
                break;
            };
            let lane = self.lane(item.owner);
            if let Some(doc) = &lane.live {
                doc.port
                    .document()
                    .expect("only document edits wait here")
                    .admitted(item.work.edit);
            }
            ready.push_back(item);
        }
        for item in ready {
            let lane = self.lane(item.owner);
            let mut open = Open::new(item.freeze());
            if let Some(peer) = peer {
                open.hello(peer.key);
            }
            lane.writes.push_back(open);
        }
        if let Some(peer) = peer {
            for lane in &mut self.lanes {
                lane.refresh(peer);
                if lane.live.as_ref().is_some_and(|s| s.up) {
                    self.up.get_or_insert_with(Instant::now);
                }
            }
        } else {
            for lane in &mut self.lanes {
                if lane.live.as_ref().is_some_and(|d| d.port.ended()) {
                    lane.live = None;
                }
            }
        }
        // Nothing below the fence could ever have reached the socket.
        // A stopped worker can no longer advance it. Wake any waiter
        // that missed the allowance earlier in this same collection.
        for lane in self.lanes.iter_mut().filter(|l| l.live.is_none()) {
            // Each lane has one worker and fences in submission order.
            let Some(last) = lane.writes.back() else {
                continue;
            };
            let status = last.item.disk.status();
            if !status.stopped {
                continue;
            }
            while let Some(lost) = lane.writes.pop_back_if(|w| status.durable < w.item.fence) {
                hub.orders.lock().unwrap().settle(lost.item.work);
                hub.wake.notify_one();
            }
        }
        self.lanes
            .retain(|l| l.live.is_some() || l.retired.is_some() || !l.writes.is_empty());
        self.lanes.iter().any(Lane::busy)
            || self.tree.recording()
            || hub.commands.get().is_some_and(crate::tree::Commands::busy)
    }

    pub fn lost(&mut self, hub: &Hub) {
        self.tree.lost(hub);
        for lane in &mut self.lanes {
            if let Some(doc) = &mut lane.live {
                doc.lost();
            }
            lane.retired = None;
        }
        self.upload = None;
        self.up = None;
    }

    fn clicked(&mut self, hub: &Hub) -> Round<()> {
        self.tree.clicked(hub)?;
        for lane in &mut self.lanes {
            if let Some(stream) = &mut lane.live {
                stream.prompt();
            }
            for w in &mut lane.writes {
                if w.needs_author() {
                    return Err(Lost::Drop);
                }
                w.retry = None;
            }
        }
        Ok(())
    }

    /// Never take a later event ahead of an end whose heads or proof
    /// are still being read. stage.rs owns the bounded credit meanwhile.
    fn receive(&mut self, event: Event, limits: &Limits) -> Round<()> {
        let id = match &event {
            Event::Installable(i) => i.subscription,
            Event::Reset { subscription, .. } => *subscription,
        };
        let Some(doc) = self
            .lanes
            .iter_mut()
            .filter_map(|l| l.live.as_mut())
            .find(|d| d.subscription == Some(id))
        else {
            return Err(Failure::Protocol.into());
        };
        doc.receive(event, limits)
    }

    pub(super) async fn serve<S: AsyncRead + AsyncWrite + Unpin>(
        &mut self,
        d: &Driver,
        mut socket: Socket<S>,
    ) -> Round<()> {
        let mut clicks = d.hub.clicks();
        let mut ahead = 0usize;
        if let Some(commands) = d.hub.commands.get() {
            commands.connected();
        }
        for lane in &mut self.lanes {
            for w in &mut lane.writes {
                w.hello(socket.peer.key);
            }
        }
        while !d.hub.ending() {
            if !self.collect(&d.hub, Some(socket.peer)) {
                return Ok(());
            }
            let now = d.hub.clicks();
            if clicks != now {
                // Even a read-only window with no in-flight edit needs
                // a fresh session to see a newly granted author.
                if socket.peer.author.is_none() {
                    return Err(Lost::Drop);
                }
                self.clicked(&d.hub)?;
                clicks = now;
            }
            // Release windows before spending a new one, including a
            // close and reopen that raced on different shell threads.
            if let Some(subscription) = self.lanes.iter_mut().find_map(Lane::close) {
                match socket
                    .call(&Call::StreamClose(StreamClose { subscription }))
                    .await?
                {
                    Ok(Reply::StreamClose(_)) => continue,
                    _ => return Err(Failure::Protocol.into()),
                }
            }
            // Commands form one more lane, even while the tree is closed.
            // Offer each existing stream one turn before its next call.
            let skipped = ahead > 0;
            let mut ran = !skipped && self.tree.turn(d, &mut socket, &mut self.upload).await?;
            if ran {
                ahead = self.lanes.len();
            } else {
                for _ in 0..self.lanes.len() {
                    let lane = self.lanes.front_mut().unwrap();
                    let settling = lane.live.as_ref().is_some_and(|s| {
                        matches!(s.port, Endpoint::Tree(_)) && s.subscription.is_none()
                    }) && d
                        .hub
                        .commands
                        .get()
                        .is_some_and(crate::tree::Commands::checking);
                    ran = !settling && lane.turn(d, &mut socket, &mut self.upload).await?;
                    self.lanes.rotate_left(1);
                    ahead = ahead.saturating_sub(1);
                    if ran {
                        break;
                    }
                }
                if !ran {
                    ahead = 0;
                }
            }
            if self.lanes.iter().filter_map(|l| l.live.as_ref()).any(|s| {
                s.staging() || s.closing.is_some() || s.subscription.is_some() && s.port.full()
            }) {
                continue;
            }
            let until = if ran || skipped {
                Some(Instant::now())
            } else {
                self.lanes
                    .iter()
                    .filter_map(Lane::until)
                    .chain(self.tree.until())
                    .min()
            };
            if let Some(event) = socket.event(until).await? {
                self.receive(event, &socket.limits)?;
            }
        }
        Err(Lost::Stop)
    }
}

pub(super) fn pause(hub: &Hub, code: deve_editor::Code) {
    if let Some(port) = hub.tree() {
        port.access(None, Access::Paused(code.clone()));
    }
    for port in hub.live() {
        port.access(None, Access::Paused(code.clone()));
    }
}

#[test]
fn clicks_shorten_stream_and_edit_pauses_together() {
    use crate::{
        Files,
        backup::example,
        client,
        files::tests::Scratch,
        shell::tests::{begin, complete, edit},
    };
    let tmp = Scratch::new();
    let b = example();
    let (app, d) = client(b.repo, b.store, Files::open(&tmp.0).unwrap()).unwrap();
    let mut doc = begin(&app, false);
    doc.send(edit(1)).unwrap();
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .unwrap()
        .block_on(async {
            let mut deck = Deck::default();
            assert!(deck.collect(&d.hub, None));
            let lane = deck.lanes.front_mut().unwrap();
            let write = &mut lane.writes[0];
            let work = &write.item.work;
            work.ticket.sent.set(work.frozen.identity()).unwrap();
            write.hello(b.key);
            assert!(write.status_first());
            write.retry = Some(Instant::now() + crate::policy::SLOW);
            let stream = lane.live.as_mut().unwrap();
            let reset = Event::Reset {
                subscription: 1,
                code: ErrorCode::ResourceExhaustedVersions,
                limit: None,
            };
            assert!(
                stream
                    .receive(reset, &deve_protocol::limits::HostLimits::default().wire)
                    .is_ok()
            );
            let later = Instant::now() + crate::policy::SLOW;
            assert!(stream.until().is_some_and(|t| t < later));
            assert!(deck.clicked(&d.hub).is_ok());
            let lane = &deck.lanes[0];
            assert!(
                lane.live
                    .as_ref()
                    .unwrap()
                    .until()
                    .is_none_or(|t| t > later)
            );
            assert!(lane.writes[0].retry.is_none());
        });
    complete(doc.close(vec![])).unwrap();
    complete(d.records.stop()).unwrap();
}
