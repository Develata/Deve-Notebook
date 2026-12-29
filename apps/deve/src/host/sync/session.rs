//! One Open, two independent flows, over a connection that can outlive it.
//! Dropping the future drops the connection, with partial input and pending
//! replies.
pub(super) mod io;
use self::io::{Port, Settled};
use super::parking::can_park;
use super::peer::{Lanes, Peer, Rested, Wire};
use super::places::{Follower, Ticket};
use super::{intake::Intake, scratch::Witness};
use crate::host::engine::Queue;
use deve_core::sync::{Error, Follow, Frozen, Offers, Receiver, Scratch, Source, want};
use deve_ledger::{
    State,
    store::{DeliveryPosition, PeerFrame, Pending, Reader},
};
use deve_model::wire::{Bytes, Digest, sync::*};
use deve_protocol::{server::Admission, sync::Assembly};
use std::{cell::Cell, future::poll_fn, sync::Arc, task::Poll};
use tokio::sync::watch;

type Result<T> = std::result::Result<T, Abort>;

enum Exit {
    Local,
    Peer(Result<()>),
    Displaced,
    /// Both ends have everything.
    Rest,
}

async fn first<T>(a: impl Future<Output = T>, b: impl Future<Output = T>) -> T {
    let (mut a, mut b) = (std::pin::pin!(a), std::pin::pin!(b));
    poll_fn(|cx| match a.as_mut().poll(cx) {
        Poll::Pending => b.as_mut().poll(cx),
        done => done,
    })
    .await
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

/// What one peer takes of an open store and of the process while it is served.
pub(super) struct Session {
    pub comparison: super::comparison::Comparison,
    #[cfg(test)]
    pub after_empty: Option<Arc<dyn Fn() + Send + Sync>>,
    #[cfg(test)]
    pub before_slice: Option<Arc<dyn Fn() + Send + Sync>>,
    pub queue: Queue,
    pub tip: watch::Receiver<DeliveryPosition>,
    pub opening: watch::Receiver<crate::host::engine::Opening>,
    pub reader: Reader,
    #[cfg(test)]
    pub witness_pool: Option<Scratch>,
    pub pool: Scratch,
    pub writer: Arc<deve_core::sync::Reservation>,
    pub admission: Admission,
    pub caps: Pending,
    pub slots: usize,
    /// How long nothing happens before the peer is put away.
    pub quiet: std::time::Duration,
    // The place outlives the reader, scratch pool and codec reservation.
    pub follower: Arc<Follower>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.follower.attempt.cancel();
        self.pool.cancel();
    }
}

async fn subscribed<P, T>(
    tip: &watch::Receiver<P>,
    capture: impl Future<Output = Result<T>>,
) -> Result<(watch::Receiver<P>, T)> {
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
    /// Serve the peer until the connection ends or, as `Some`, until nothing
    /// is left to exchange and it can be put away.
    pub async fn run(self, mut peer: Box<Peer>) -> Result<Option<Box<Peer>>> {
        let attempt = self.follower.attempt.clone();
        let mut changes = attempt.changes();
        let mut withdrawn = std::pin::pin!(async {
            if let Some(watch) = changes.as_mut() {
                loop {
                    attempt.allowed()?;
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
        let rested = peer.rested.take();
        let result = {
            let Peer { wire, lanes, .. } = &mut *peer;
            let lanes = &*lanes;
            let mut opening = self.opening.clone();
            let mut stopped = std::pin::pin!(opening.wait_for(|v| v.is_err()));
            let work = self.exchange(lanes, rested);
            let mut io = std::pin::pin!(io::pump(wire, lanes, work, &self));
            poll_fn(|cx| {
                if stopped.as_mut().poll(cx).is_ready() {
                    return Poll::Ready(Err(Abort::Store));
                }
                if let Poll::Ready(r) = withdrawn.as_mut().poll(cx) {
                    return Poll::Ready(r);
                }
                attempt.allowed()?;
                io.as_mut().poll(cx)
            })
            .await
        };
        attempt.allowed()?;
        if matches!(result, Ok(Exit::Rest)) {
            let settled = peer.lanes.ports[0].settled.take();
            peer.rested = Some(settled.expect("nothing left to offer").rested);
            // The place first: somebody may be waiting for it.
            drop(self);
            return Ok(Some(peer.put_away().await));
        }
        if attempt.lease.get().is_some() {
            // With both lanes retired there is no further authenticated use.
            return match result? {
                Exit::Peer(r) => r,
                Exit::Displaced => Err(Abort::Busy),
                Exit::Local | Exit::Rest => Ok(()),
            }
            .map(|()| None);
        }
        attempt.cancel();
        self.pool.cancel();
        let result = match result {
            Ok(Exit::Peer(answer)) => return answer.map(|()| None),
            Ok(Exit::Displaced) => {
                // The successor waits for our last reference.
                peer.wire.leave(Abort::Busy).await;
                return Err(Abort::Busy);
            }
            Ok(Exit::Local | Exit::Rest) => Ok(()),
            Err(reason) => Err(reason),
        };
        if !matches!(result, Err(Abort::Reset | Abort::Store)) {
            peer.wire.finish(&result).await;
        }
        result.map(|()| None)
    }

    async fn exchange(&self, lanes: &Lanes, rested: Option<Rested>) -> Result<()> {
        let [tx, rx] = &lanes.ports;
        let mut supported = Bytes(vec![0; 8192]);
        for &v in self.reader.supported_versions() {
            supported.0[v as usize / 8] |= 1 << (v % 8)
        }
        if let Some(Rested { at, versions }) = rested {
            for port in [tx, rx] {
                port.release(self).await?
            }
            let follow = Follow::from(
                self.reader.clone(),
                self.pool.clone(),
                at,
                self.slots,
                WINDOW,
            );
            // This checks the position, before the peer's next word counts.
            let mut tip = self.tip.clone();
            let next = self.batch(follow, &versions, &mut tip).await?;
            return first(
                self.following(lanes, next, versions, tip),
                self.units(lanes, None, supported),
            )
            .await;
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
        self.follower.attempt.allowed()?;
        let capture_attempt = self.follower.attempt.clone();
        let (tip, cut) = subscribed(
            &self.tip,
            self.compare(move || {
                capture_attempt.allowed().map_err(|_| Error::Invalid)?;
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
        (lanes.report)(false, &rx.progress.borrow());
        first(
            self.source(lanes, cut.clone(), peer.clone(), Arc::new(versions), tip),
            self.receive(lanes, cut, peer, m, supported),
        )
        .await
    }
    async fn source(
        &self,
        lanes: &Lanes,
        cut: Arc<Frozen>,
        peer: Body,
        versions: Arc<Bytes>,
        mut tip: watch::Receiver<DeliveryPosition>,
    ) -> Result<()> {
        let port = &lanes.ports[0];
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
        let follow = self.offer(lanes, plan).await?;
        let next = self.batch(follow, &versions, &mut tip).await?;
        self.following(lanes, next, versions, tip).await
    }

    /// The rows after the position, if there are any. The tip is looked at
    /// first, so a commit from here on is seen as a change of it.
    async fn batch(
        &self,
        follow: Follow,
        versions: &Arc<Bytes>,
        tip: &mut watch::Receiver<DeliveryPosition>,
    ) -> Result<(Follow, Option<Offers>)> {
        tip.borrow_and_update();
        let supported = versions.clone();
        #[cfg(test)]
        let after_empty = self.after_empty.clone();
        self.compare(move || {
            let b = follow.batch(&supported)?;
            #[cfg(test)]
            if b.is_none()
                && let Some(stop) = after_empty
            {
                stop();
            }
            Ok((follow, b))
        })
        .await
    }

    async fn following(
        &self,
        lanes: &Lanes,
        mut next: (Follow, Option<Offers>),
        versions: Arc<Bytes>,
        mut tip: watch::Receiver<DeliveryPosition>,
    ) -> Result<()> {
        let port = &lanes.ports[0];
        loop {
            let follow = match next {
                (_, Some(plan)) => self.offer(lanes, plan).await?,
                (follow, None) => {
                    // A commit during batch invalidates this empty observation.
                    if !tip.has_changed().map_err(|_| Abort::Reset)? {
                        port.settled.replace(Some(Settled {
                            tip: tip.clone(),
                            rested: Rested {
                                at: follow.position(),
                                versions: versions.clone(),
                            },
                        }));
                        tip.changed().await.map_err(|_| Abort::Reset)?;
                        port.settled.take();
                    }
                    follow
                }
            };
            next = self.batch(follow, &versions, &mut tip).await?;
        }
    }
    async fn offer(&self, lanes: &Lanes, mut plan: Offers) -> Result<Follow> {
        let port = &lanes.ports[0];
        let waiting = |waiting| {
            port.progress.borrow_mut().waiting = waiting;
            (lanes.report)(true, &port.progress.borrow());
        };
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
        port.progress.borrow_mut().skipped = Some(skipped_versions.clone());
        port.send(declaration, None).await?;
        for _ in 0..pages {
            if bytes > PART as u64 {
                let mut ready = port.recv().await?.1;
                if matches!(ready, Body::Queued { .. }) {
                    waiting(true);
                    ready = port.wait().await.1;
                    waiting(false);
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
                port.progress.borrow_mut().gap = true
            }
        }
        let (end, follow) = self
            .compare(move || Ok((plan.page()?, plan.follow()?)))
            .await?;
        port.send(end, None).await?;
        port.release(self).await?;
        let (position, states, head_gap) = match port.recv().await?.1 {
            Body::Done {
                position,
                states,
                head_gap,
            } => (position, states.0[0], head_gap),
            Body::Incomplete { position } => (position, 0, None),
            _ => return Err(Abort::Protocol),
        };
        let mut progress = port.progress.borrow_mut();
        (progress.states, progress.head_gap) = (states, head_gap);
        progress.finish(position);
        (lanes.report)(true, &progress);
        Ok(follow)
    }

    async fn receive(
        &self,
        lanes: &Lanes,
        cut: Arc<Frozen>,
        peer: Body,
        m: u64,
        supported: Bytes,
    ) -> Result<()> {
        let port = &lanes.ports[1];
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
        self.units(lanes, Some(receiver), supported).await
    }

    /// The first unit after a comparison follows at once. Any other comes when
    /// the peer has something new.
    async fn units(
        &self,
        lanes: &Lanes,
        mut initial: Option<Receiver>,
        supported: Bytes,
    ) -> Result<()> {
        let port = &lanes.ports[1];
        let waiting = |waiting| {
            port.progress.borrow_mut().waiting = waiting;
            (lanes.report)(false, &port.progress.borrow());
        };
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
                        waiting(true);
                        ticket.ready().await;
                        waiting(false);
                    }
                    port.send(Body::Ready { index }, Some(plan)).await?
                }
                let (m, page) = port.recv().await?;
                let (mask, seen) = self.page(port, m, page, ticket).await?;
                states |= seen;
                let receipt = if mask.0.iter().any(|&b| b != 0) {
                    port.progress.borrow_mut().gap = true;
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
            let reply = if port.progress.borrow().gap {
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
            let mut progress = port.progress.borrow_mut();
            progress.skipped = Some(skipped_versions);
            (progress.states, progress.head_gap) = (states, head_gap);
            progress.finish(position);
            (lanes.report)(false, &progress);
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
