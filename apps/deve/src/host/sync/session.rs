//! One Open, two independent flows. A borrowed future owns the entire
//! connection so dropping it also drops partial input and pending replies.
pub(super) mod io;
use self::io::Port;
use super::places::{Follower, Ticket};
use super::{intake::Intake, scratch::Witness};
use crate::host::engine::Queue;
use deve_core::sync::{Error, Frozen, Offers, Receiver, Scratch, Source, want};
use deve_ledger::{
    State,
    store::{PeerFrame, Pending, Reader},
};
use deve_model::wire::{Bytes, Digest, sync::*};
use deve_protocol::{
    server::Admission,
    sync::{Assembly, Socket},
};
use std::{cell::Cell, future::poll_fn, sync::Arc, task::Poll};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::watch,
};

type Result<T> = std::result::Result<T, Abort>;

enum Exit {
    Local,
    Peer(Result<()>),
    Displaced,
}

pub(super) struct Binding(pub(super) Digest);
#[cfg(all(test, feature = "testkit"))]
impl Binding {
    pub fn fixture(n: u8) -> Self {
        Self([n; 32])
    }
}
#[derive(Default, Clone, Debug)]
pub(in crate::host) struct Progress {
    pub scan: Option<Position>,
    pub covered: Option<Position>,
    pub gap: bool,
    pub waiting: bool,
    pub states: u8,
    pub head_gap: Option<bool>,
    pub skipped: Option<Bytes>,
}
impl Progress {
    fn finish(&mut self, p: Position) {
        if !self.gap {
            self.covered = Some(p.clone())
        }
        self.scan = Some(p)
    }
}
#[derive(Default)]
pub(in crate::host) struct Retry(Cell<u32>);
impl Retry {
    pub(super) fn next(&self) -> std::time::Duration {
        let n = self.0.get();
        self.0.set((n + 1).min(6));
        std::time::Duration::from_secs(1 << n)
    }
}
type Report = Box<dyn Fn(bool, &Progress)>;

pub(super) struct Session {
    pub comparison: super::comparison::Comparison,
    pub retry: std::rc::Rc<Retry>,
    pub binding: Binding,
    #[cfg(test)]
    pub handoff: Box<dyn Fn(&Push) -> bool>,
    #[cfg(test)]
    pub ignore: Box<dyn Fn(&Push) -> bool>,
    #[cfg(test)]
    pub after_empty: Option<Arc<dyn Fn() + Send + Sync>>,
    #[cfg(test)]
    pub before_slice: Option<Arc<dyn Fn() + Send + Sync>>,
    pub local: EndPoint,
    pub queue: Queue,
    pub tip: watch::Receiver<u64>,
    pub opening: watch::Receiver<crate::host::engine::Opening>,
    pub reader: Reader,
    #[cfg(test)]
    pub witness_pool: Option<Scratch>,
    pub pool: Scratch,
    pub writer: Arc<deve_core::sync::Reservation>,
    pub admission: Admission,
    pub caps: Pending,
    pub slots: usize,
    pub report: Report,
    // The place outlives the reader, scratch pool and codec reservation.
    pub follower: Arc<Follower>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.follower.attempt.cancel();
        self.pool.cancel();
    }
}

async fn subscribed<T>(
    tip: &watch::Receiver<u64>,
    capture: impl Future<Output = Result<T>>,
) -> Result<(watch::Receiver<u64>, T)> {
    let mut subscription = tip.clone();
    subscription.borrow_and_update();
    let cut = capture.await?;
    Ok((subscription, cut))
}

#[test]
fn watch_precedes_capture() {
    let (publish, tip) = watch::channel(0);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let (watch, _) = runtime
        .block_on(subscribed(&tip, async {
            assert_eq!(publish.receiver_count(), 2);
            publish.send_replace(1);
            Ok(())
        }))
        .unwrap();
    assert!(watch.has_changed().unwrap());
}

impl Session {
    async fn compare<T: Send + 'static>(
        &self,
        f: impl FnOnce() -> std::result::Result<T, Error> + Send + 'static,
    ) -> Result<T> {
        self.comparison.run(&self.queue, &self.follower, f).await
    }
    fn failure(&self, e: Error) -> Abort {
        match e {
            Error::Store(e) => {
                self.queue.send(crate::host::engine::Work::StoreFailed(e));
                Abort::Store
            }
            Error::Limit => Abort::Limit,
            Error::Invalid => Abort::Protocol,
            _ => Abort::Reset,
        }
    }
    #[cfg(test)]
    pub async fn run<S: AsyncRead + AsyncWrite + Unpin>(self, stream: S) -> Result<()> {
        let last_read = Cell::new(tokio::time::Instant::now());
        let socket = io::within(
            5,
            Socket::upgrade(
                io::Watched(stream, &last_read),
                self.local == EndPoint::Acceptor,
                "ws://localhost/sync",
            ),
        )
        .await?
        .map_err(|_| Abort::Reset)?;
        self.connected(socket, &last_read).await
    }
    pub(super) async fn connected<S: AsyncRead + AsyncWrite + Unpin>(
        self,
        mut socket: Socket<S>,
        last_read: &Cell<tokio::time::Instant>,
    ) -> Result<()> {
        let attempt = &self.follower.attempt;
        let mut changes = attempt.changes();
        let mut withdrawn = std::pin::pin!(async {
            if let Some(watch) = changes.as_mut() {
                loop {
                    attempt.allowed(|| ())?;
                    if matches!(
                        tokio::time::timeout(std::time::Duration::from_secs(1), watch.changed())
                            .await,
                        Ok(Err(_))
                    ) {
                        return Err(Abort::Authority);
                    }
                }
            }
            std::future::pending::<Result<Exit>>().await
        });
        let remote = match self.local {
            EndPoint::Dialler => EndPoint::Acceptor,
            EndPoint::Acceptor => EndPoint::Dialler,
        };
        let ports =
            [self.local.clone(), remote].map(|e| Port::new(self.binding.0, e, self.queue.repo));
        let result = {
            let mut opening = self.opening.clone();
            let mut stopped = std::pin::pin!(opening.wait_for(|v| v.is_err()));
            let mut io = std::pin::pin!(io::pump(
                &mut socket,
                last_read,
                &ports,
                self.exchange(&ports),
                &self
            ));
            poll_fn(|cx| {
                if stopped.as_mut().poll(cx).is_ready() {
                    return Poll::Ready(Err(Abort::Store));
                }
                if let Poll::Ready(r) = withdrawn.as_mut().poll(cx) {
                    return Poll::Ready(r);
                }
                attempt.allowed(|| ())?;
                io.as_mut().poll(cx)
            })
            .await
        };
        attempt.allowed(|| ())?;
        if attempt.lease.get().is_some() {
            // With both lanes retired there is no further authenticated use.
            return match result? {
                Exit::Peer(r) => r,
                Exit::Displaced => Err(Abort::Busy),
                Exit::Local => Ok(()),
            };
        }
        self.follower.attempt.cancel();
        self.pool.cancel();
        let result = match result {
            Ok(Exit::Peer(answer)) => return answer,
            Ok(Exit::Displaced) => {
                // The successor waits for our last reference. Never await writable space.
                poll_fn(|cx| {
                    if matches!(socket.poll_flush(cx), Poll::Ready(Ok(())))
                        && socket
                            .start(&Push::Abort(self.binding.0, Abort::Busy))
                            .is_ok()
                    {
                        let _ = socket.poll_flush(cx);
                    }
                    Poll::Ready(())
                })
                .await;
                return Err(Abort::Busy);
            }
            Ok(Exit::Local) => Ok(()),
            Err(reason) => Err(reason),
        };
        let terminal = match &result {
            Err(Abort::Reset | Abort::Store) => return result,
            Err(reason) => Push::Abort(self.binding.0, reason.clone()),
            Ok(()) => Push::Stop(self.binding.0),
        };
        let _ = io::within(5, async {
            poll_fn(|cx| socket.poll_flush(cx)).await?;
            socket.start(&terminal)?;
            poll_fn(|cx| socket.poll_flush(cx)).await
        })
        .await;
        result
    }
    async fn exchange(&self, [tx, rx]: &[Port; 2]) -> Result<()> {
        let mut supported = Bytes(vec![0; 8192]);
        for &v in self.reader.supported_versions() {
            supported.0[v as usize / 8] |= 1 << (v % 8)
        }
        tx.send(
            Body::Hello {
                repo: self.queue.repo,
                versions: supported.clone(),
                message: MESSAGE as u32,
                part: PART as u32,
                window: WINDOW as u32,
                items: ITEMS as u32,
            },
            None,
        )
        .await?;
        let (_, Body::Hello { versions, .. }) = io::within(10, rx.wait()).await? else {
            return Err(Abort::Protocol);
        };
        let pool = self.pool.clone();
        let reader = self.reader.clone();
        self.follower.attempt.allowed(|| ())?;
        let capture_attempt = self.follower.attempt.clone();
        let (tip, cut) = subscribed(
            &self.tip,
            self.compare(move || {
                capture_attempt.allowed(|| ()).map_err(|_| Error::Invalid)?;
                Frozen::capture(&reader, &pool).map(Arc::new)
            }),
        )
        .await?;
        for port in [tx, rx] {
            let pool = &self.pool;
            #[cfg(test)]
            let pool = self.witness_pool.as_ref().unwrap_or(pool);
            port.attach(&cut, pool)
        }
        tx.send(cut.cut(), None).await?;
        let (m, peer) = rx.recv().await?;
        let incoming = Progress::default();
        (self.report)(false, &incoming);
        let mut sending = std::pin::pin!(self.source(tx, cut.clone(), peer.clone(), versions, tip));
        let mut receiving = std::pin::pin!(self.receive(rx, cut, peer, m, supported, incoming));
        poll_fn(|cx| {
            if let Poll::Ready(r) = sending.as_mut().poll(cx) {
                return Poll::Ready(r);
            }
            receiving.as_mut().poll(cx)
        })
        .await
    }
    async fn source(
        &self,
        port: &Port,
        cut: Arc<Frozen>,
        peer: Body,
        versions: Bytes,
        mut tip: watch::Receiver<u64>,
    ) -> Result<()> {
        let diff = if matches!(
            cut.cut(),
            Body::Cut {
                digests: Some(_),
                ..
            }
        ) {
            Some(port.recv().await?.1)
        } else {
            None
        };
        let width = self.slots;
        let (mut source, dir) = self
            .compare(move || Source::start(cut, &peer, diff.as_ref(), width))
            .await?;
        port.send(dir, None).await?;
        let mut reply = None;
        let hint = loop {
            let body;
            (source, body) = self
                .compare(move || {
                    let b = source.advance(reply.as_ref())?;
                    Ok((source, b))
                })
                .await?;
            let last = matches!(body, Body::Boundary { .. });
            port.send(body, None).await?;
            let answer = port.recv().await?.1;
            if last {
                break answer;
            }
            reply = Some(answer);
        };
        let supported = versions.clone();
        let plan = self
            .compare(move || source.plan(&hint, &supported, width, WINDOW))
            .await?;
        let mut progress = Progress::default();
        let mut follow = self.offer(port, plan, &mut progress).await?;
        loop {
            tip.borrow_and_update();
            let supported = versions.clone();
            let batch;
            #[cfg(test)]
            let after_empty = self.after_empty.clone();
            (follow, batch) = self
                .compare(move || {
                    let b = follow.batch(&supported)?;
                    #[cfg(test)]
                    if b.is_none()
                        && let Some(stop) = after_empty
                    {
                        stop();
                    }
                    Ok((follow, b))
                })
                .await?;
            if let Some(plan) = batch {
                follow = self.offer(port, plan, &mut progress).await?;
                continue;
            }
            // A commit during batch invalidates this empty observation.
            if tip.has_changed().map_err(|_| Abort::Reset)? {
                continue;
            }
            port.park(Some(tip.clone()));
            tip.changed().await.map_err(|_| Abort::Reset)?;
            port.park(None);
        }
    }
    async fn offer(
        &self,
        port: &Port,
        mut plan: Offers,
        progress: &mut Progress,
    ) -> Result<deve_core::sync::Follow> {
        let declaration = plan.declaration().map_err(|e| self.failure(e))?;
        let Body::Plan {
            pages,
            bytes,
            ref skipped_versions,
            ..
        } = declaration
        else {
            return Err(Abort::Protocol);
        };
        progress.skipped = Some(skipped_versions.clone());
        port.send(declaration, None).await?;
        for _ in 0..pages {
            if bytes > PART as u64 {
                let mut ready = port.recv().await?.1;
                if matches!(ready, Body::Queued { .. }) {
                    progress.waiting = true;
                    (self.report)(true, progress);
                    ready = port.wait().await.1;
                    progress.waiting = false;
                    (self.report)(true, progress);
                }
                if !matches!(ready, Body::Ready { .. }) {
                    return Err(Abort::Protocol);
                }
            }
            let page;
            (plan, page) = self
                .compare(move || {
                    let p = plan.page()?;
                    Ok((plan, p))
                })
                .await?;
            let exact = matches!(
                page,
                Body::Page {
                    mode: Mode::Exact,
                    ..
                }
            );
            port.send(page, None).await?;
            let selection = if exact {
                Some(port.recv().await?.1)
            } else {
                None
            };
            for i in 0..(WINDOW / PART) as u64 {
                let selected = selection.clone();
                let piece;
                (plan, piece) = self
                    .compare(move || {
                        let p = plan.part(selected.as_ref(), i)?;
                        Ok((plan, p))
                    })
                    .await?;
                let Some(part) = piece else {
                    break;
                };
                port.send(part, None).await?;
            }
            if matches!(port.wait().await.1, Body::Deferred { .. }) {
                progress.gap = true
            }
        }
        let (end, follow) = self
            .compare(move || Ok((plan.page()?, plan.follow()?)))
            .await?;
        port.send(end, None).await?;
        port.release(self).await?;
        let position = match port.recv().await?.1 {
            Body::Done {
                position,
                states,
                head_gap,
            } => {
                progress.states = states.0[0];
                progress.head_gap = head_gap;
                position
            }
            Body::Incomplete { position } => {
                progress.states = 0;
                progress.head_gap = None;
                position
            }
            _ => return Err(Abort::Protocol),
        };
        progress.finish(position);
        (self.report)(true, progress);
        Ok(follow)
    }

    async fn receive(
        &self,
        port: &Port,
        cut: Arc<Frozen>,
        peer: Body,
        m: u64,
        supported: Bytes,
        mut progress: Progress,
    ) -> Result<()> {
        let (mut receiver, diff) = self.compare(move || Receiver::start(cut, &peer)).await?;
        if let Some(diff) = diff {
            port.send(diff, Some(m)).await?
        }
        loop {
            let (m, b) = port.recv().await?;
            if matches!(b, Body::Boundary { .. }) {
                let hint;
                (receiver, hint) = self
                    .compare(move || {
                        let h = receiver.boundary(&b)?;
                        Ok((receiver, h))
                    })
                    .await?;
                port.send(hint, Some(m)).await?;
                break;
            }
            let answer;
            (receiver, answer) = self
                .compare(move || {
                    let a = receiver.answer(&b)?;
                    Ok((receiver, a))
                })
                .await?;
            if let Some(answer) = answer {
                port.send(answer, Some(m)).await?
            }
        }
        let mut initial = Some(receiver);
        loop {
            let (
                plan,
                Body::Plan {
                    pages,
                    bytes,
                    position,
                    skipped_versions,
                    ..
                },
            ) = (if initial.is_some() {
                port.recv().await?
            } else {
                port.wait().await
            })
            else {
                return Err(Abort::Protocol);
            };
            if skipped_versions
                .0
                .iter()
                .zip(&supported.0)
                .any(|(a, b)| a & b != 0)
            {
                return Err(Abort::Protocol);
            }
            let mut states = 0;
            for index in 0..pages {
                let ticket = Arc::new(self.follower.ticket(bytes, false).ok_or(Abort::Busy)?);
                if bytes > PART as u64 {
                    if ticket.queued() {
                        port.send(Body::Queued { index }, Some(plan)).await?;
                        progress.waiting = true;
                        (self.report)(false, &progress);
                        ticket.ready().await;
                        progress.waiting = false;
                        (self.report)(false, &progress);
                    }
                    port.send(Body::Ready { index }, Some(plan)).await?
                }
                let (m, page) = port.recv().await?;
                let (mask, seen) = self.page(port, m, page, ticket).await?;
                states |= seen;
                let receipt = if mask.0.iter().any(|&b| b != 0) {
                    progress.gap = true;
                    Body::Deferred { page: index, mask }
                } else {
                    Body::Recorded { page: index }
                };
                port.send(receipt, Some(m)).await?;
            }
            let (end, Body::End { .. }) = port.recv().await? else {
                return Err(Abort::Protocol);
            };
            port.release(self).await?;
            let head_gap = if let Some(r) = initial.take() {
                Some(self.compare(move || r.head_gap()).await?)
            } else {
                None
            };
            progress.skipped = Some(skipped_versions);
            progress.states = states;
            progress.head_gap = head_gap;
            let reply = if progress.gap {
                Body::Incomplete {
                    position: position.clone(),
                }
            } else {
                Body::Done {
                    position: position.clone(),
                    states: Bytes(vec![states]),
                    head_gap,
                }
            };
            port.send(reply, Some(end)).await?;
            progress.finish(position);
            (self.report)(false, &progress);
        }
    }

    async fn page(
        &self,
        port: &Port,
        m: u64,
        page: Body,
        ticket: Arc<Ticket>,
    ) -> Result<(Bytes, u8)> {
        let Body::Page { mode, slots, .. } = &page else {
            return Err(Abort::Protocol);
        };
        let mut selected: Vec<_> = (0..slots.len()).collect();
        if *mode == Mode::Exact {
            let reader = self.reader.clone();
            let request = page.clone();
            let selection = self
                .queue
                .visit(&self.follower.attempt, true, move |_| {
                    match want(&reader, &request) {
                        Err(Error::Store(e)) => Err(e),
                        r => Ok(r),
                    }
                })
                .await
                .map_err(|_| Abort::Reset)?
                .map_err(|e| self.failure(e))?;
            let Body::Want { mask } = &selection else {
                return Err(Abort::Protocol);
            };
            selected.retain(|&i| mask.0[i / 8] & (1 << (i % 8)) != 0);
            port.send(selection, Some(m)).await?;
        }
        let size = selected
            .iter()
            .map(|&i| slots[i].length as usize)
            .sum::<usize>();
        let mut page_state = Intake::new(slots.len(), selected);
        if size > 0 {
            let mut assembly = port.assemble(&self.admission)?;
            let start = tokio::time::Instant::now();
            let end = start + std::time::Duration::from_millis(assembly.deadline());
            for _ in 0..size.div_ceil(PART) {
                let part = tokio::time::timeout_at(end, port.recv())
                    .await
                    .map_err(|_| Abort::Timeout)??;
                assembly.stage(&part.1, start.elapsed().as_millis() as u64)?;
            }
            let mut frames = assembly.finish(|b| {
                deve_ledger::parse_frame(b)
                    .map(|f| deve_ledger::op_id(f.body))
                    .map_err(|_| Abort::Copy)
            })?;
            let caps = self.caps;
            for _ in 0..slots.len() {
                let guard = ticket.clone();
                #[cfg(test)]
                let before_slice = self.before_slice.clone();
                let charge = self.writer.clone();
                let check = self.follower.attempt.clone();
                let result = self
                    .queue
                    .visit(&self.follower.attempt, true, move |engine| {
                        let _guard = guard;
                        #[cfg(test)]
                        if let Some(stop) = before_slice {
                            stop();
                        }
                        let _charge = charge;
                        let mut input =
                            Vec::with_capacity(frames.iter().count() - page_state.consumed);
                        input.extend(frames.iter().skip(page_state.consumed).map(|(s, wire)| {
                            PeerFrame {
                                wire,
                                received: s.received,
                            }
                        }));
                        let answer = match check.intake_limits(&input, caps) {
                            Ok((caps, frames)) => page_state.slice(
                                engine,
                                &input,
                                caps,
                                deve_ledger::store::DeliverySliceLimits {
                                    frames,
                                    ..Default::default()
                                },
                            )?,
                            Err(e) => Err(e),
                        };
                        Ok((answer, page_state, frames))
                    })
                    .await
                    .map_err(|_| Abort::Reset)?;
                result.0?;
                (page_state, frames) = (result.1, result.2);
                if page_state.complete() {
                    break;
                }
            }
            if !page_state.complete() {
                return Err(Abort::Limit);
            }
        }
        let reader = self.reader.clone();
        let ids: Vec<_> = slots.iter().map(|s| s.id).collect();
        let mask = page_state.withheld;
        self.queue
            .visit(&self.follower.attempt, true, move |_| {
                reader.at_cut(|view| {
                    let mut states = 0;
                    for (i, id) in ids.into_iter().enumerate() {
                        if mask.0[i / 8] & (1 << (i % 8)) != 0 {
                            continue;
                        }
                        states |= match view.record_state(id)? {
                            Some(State::Admitted) => 1,
                            Some(State::Parked) => 2,
                            Some(State::Held(_)) => 4,
                            Some(State::Rejected(_)) => 8,
                            None => return Ok(Err(Abort::Copy)),
                        }
                    }
                    Ok(Ok((mask, states)))
                })
            })
            .await
            .map_err(|_| Abort::Reset)?
    }
}
