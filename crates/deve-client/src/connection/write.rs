//! A request can outlive both its editor's interest and the window.
//! Its bytes are charged until the terminal evidence is complete.
use super::socket::{Lost, Round, Socket, observe};
use crate::{
    Driver,
    files::Writing,
    policy::{Evidence, Next, Pause, decide},
    proof::{Pages, Proof},
    submission::{Item, Material},
};
use deve_editor::{Code, HostEvent, Then};
use deve_model::{SignerKey, wire::*};
use deve_protocol::client::Failure;
use std::io;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    time::Instant,
};

pub(super) enum Settled {
    Committed(Box<Proof>),
    Event(HostEvent),
}

enum Phase {
    Send,
    Parts,
    Status,
    Ops(Pages),
    Detail(Box<Writing>, Code),
    Held(ErrorCode),
    Invalid,
    Conflict,
    Unknown,
}

pub(super) struct Open {
    pub item: Item<Material>,
    phase: Phase,
    delay: Pause,
    reread: bool,
    pub retry: Option<Instant>,
    pub paused: Option<Code>,
}

impl Open {
    pub fn new(item: Item<Material>) -> Self {
        Self {
            item,
            phase: Phase::Send,
            delay: Pause::default(),
            reread: false,
            retry: None,
            paused: None,
        }
    }

    pub fn hello(&mut self, key: SignerKey) {
        if matches!(self.phase, Phase::Conflict | Phase::Unknown)
            || matches!(self.phase, Phase::Invalid) && self.item.work.identity().0 == key
        {
            return;
        }
        let blocked = match self.phase {
            Phase::Held(code) => Some(code),
            _ => None,
        };
        let work = &self.item.work;
        self.retry = None;
        self.paused = None;
        self.phase = match decide(Evidence::Hello {
            same_key: work.identity().0 == key,
            sent: work.ticket.sent.get().is_some(),
            blocked,
        }) {
            Next::Send => Phase::Send,
            Next::Status => Phase::Status,
            Next::Hold(code) => {
                self.paused = Some(code.name().into());
                Phase::Held(code)
            }
            Next::Unknown => Phase::Unknown,
            Next::RecordConflict => Phase::Conflict,
            _ => unreachable!("hello has no receipt"),
        };
    }

    pub fn interruptible(&self) -> bool {
        self.retry.is_some() && matches!(self.phase, Phase::Send)
    }
    pub fn needs_author(&self) -> bool {
        matches!(self.phase, Phase::Held(ErrorCode::AuthorNotBound))
    }
    pub fn held(&self) -> bool {
        matches!(self.phase, Phase::Held(_) | Phase::Invalid)
    }
    /// A contradiction ends the editor's wait but proves no settlement
    /// under S2. Retain the charge without replaying the request.
    pub fn invalidate(&mut self) -> Settled {
        self.phase = Phase::Invalid;
        self.retry = None;
        self.paused = None;
        self.unknown("ClientProtocol")
    }

    pub fn status_first(&self) -> bool {
        matches!(self.phase, Phase::Status | Phase::Conflict | Phase::Unknown)
    }

    pub fn ready(&self, upload: Option<RequestId>) -> bool {
        if self.held() || self.retry.is_some() {
            return false;
        }
        if self.status_first() {
            return true;
        }
        let work = &self.item.work;
        if (matches!(self.phase, Phase::Parts) || matches!(self.phase, Phase::Send) && work.wide)
            && upload.is_some_and(|id| id != work.ticket.id)
        {
            return false;
        }
        self.item.disk.status().durable >= self.item.fence
    }

    pub async fn turn<S: AsyncRead + AsyncWrite + Unpin>(
        &mut self,
        socket: &mut Socket<S>,
        driver: &Driver,
        upload: &mut Option<RequestId>,
    ) -> Round<Option<Settled>> {
        let work = &self.item.work;
        let next = match std::mem::replace(&mut self.phase, Phase::Status) {
            Phase::Status => match socket.call(&Call::RequestStatus(work.status())).await? {
                Ok(Reply::RequestStatus(status)) => decide(Evidence::Status(status.outcome)),
                Err(code) => return Ok(self.later(code.name(), Phase::Status)),
                _ => return Err(Failure::Protocol.into()),
            },
            phase @ (Phase::Send | Phase::Parts) => {
                if work.plan.bytes().len() > socket.limits.request_bytes as usize {
                    Next::Hold(ErrorCode::RequestTooLarge)
                } else {
                    if work.ticket.sent.set(work.identity()).is_ok() {
                        self.item.disk.sent();
                    }
                    let r = if work.wide || matches!(phase, Phase::Parts) {
                        match socket.step(&work.plan).await? {
                            Ok(None) => {
                                *upload = Some(work.ticket.id);
                                self.phase = Phase::Parts;
                                return Ok(None);
                            }
                            result => {
                                *upload = None;
                                result.map(Option::unwrap)
                            }
                        }
                    } else {
                        match socket.call(&work.direct()).await? {
                            Err(ErrorCode::RequestTooLarge) => {
                                // Only the JSON envelope did not fit.
                                self.phase = Phase::Parts;
                                return Ok(None);
                            }
                            result => result,
                        }
                    };
                    match r {
                        Ok(Reply::Command(w) | Reply::WriteFinish(w)) => {
                            let WriteOutcome::Receipt(r) = w.outcome else {
                                return Err(Failure::Protocol.into());
                            };
                            decide(Evidence::Answer(r))
                        }
                        Err(code) => decide(Evidence::Error(code)),
                        _ => return Err(Failure::Protocol.into()),
                    }
                }
            }
            Phase::Ops(mut pages) => {
                let call = pages.call().expect("more ops");
                match socket.call(&call).await? {
                    Ok(Reply::RequestDetail(RequestDetailResult {
                        content: DetailPage::Ops(ops),
                    })) => {
                        pages.add(ops).map_err(|_| Lost::Contradiction)?;
                        return self.committed(pages);
                    }
                    Err(code) => return Ok(self.page_error(code)),
                    _ => return Err(Failure::Protocol.into()),
                }
            }
            Phase::Detail(writing, reason) => {
                let call = Call::RequestDetail(writing.next.clone());
                match socket.call(&call).await? {
                    Ok(Reply::RequestDetail(RequestDetailResult {
                        content: DetailPage::Detail(b),
                    })) => {
                        if !writing.expects(&b.0) {
                            return Err(Lost::Contradiction);
                        }
                        let io = record(
                            driver,
                            tokio::time::sleep(crate::policy::SLOW),
                            move |files| writing.append(files, &b.0),
                        )
                        .await?;
                        return Ok(self.written(io, Some(reason)));
                    }
                    Err(code) => return Ok(self.page_error(code)),
                    _ => return Err(Failure::Protocol.into()),
                }
            }
            Phase::Held(_) | Phase::Invalid => unreachable!("not runnable"),
            Phase::Conflict => Next::RecordConflict,
            Phase::Unknown => Next::Unknown,
        };
        self.retry = None;
        self.paused = None;
        match next {
            Next::Status => self.phase = Phase::Status,
            Next::Send => self.phase = Phase::Send,
            Next::Committed(r) => {
                return self.committed(Pages::new(*r).map_err(|_| Lost::Contradiction)?);
            }
            Next::Record(_) | Next::RecordConflict => {
                let (key, digest) = work.identity();
                let id = work.ticket.id;
                let plan = work.plan.clone();
                let receipt = if let Next::Record(r) = next {
                    Some(r)
                } else {
                    None
                };
                let reason = receipt.as_ref().map(|r| match &r.state {
                    ReceiptState::Rejected(rejection) => Code::from(rejection.code.name()),
                    _ => unreachable!("already classified"),
                });
                let io = record(
                    driver,
                    tokio::time::sleep(crate::policy::SLOW),
                    move |files| files.record(key, id, digest, plan.bytes(), receipt.as_deref()),
                )
                .await?;
                return Ok(self.written(io, reason));
            }
            Next::Unknown => return Ok(Some(self.unknown("HostKeyChanged"))),
            Next::Hold(code) => self.hold(code),
            Next::Retry(code) => return Ok(self.later(code.name(), Phase::Send)),
            Next::Invalid => return Err(Lost::Contradiction),
        }
        Ok(None)
    }

    fn hold(&mut self, code: ErrorCode) {
        self.paused = Some(code.name().into());
        self.phase = Phase::Held(code);
    }

    fn page_error(&mut self, code: ErrorCode) -> Option<Settled> {
        // A conflict on a detail page is still a conflict, including
        // the duty to record it if the namespace changes. Recheck the
        // first changed receipt at once, then space out further attempts.
        match decide(Evidence::Error(code)) {
            Next::Status if !std::mem::replace(&mut self.reread, true) => {
                self.phase = Phase::Status
            }
            Next::Hold(code) => self.hold(code),
            _ => return self.later(code.name(), Phase::Status),
        }
        None
    }

    fn later(&mut self, code: &str, next: Phase) -> Option<Settled> {
        self.phase = next;
        self.paused = Some(code.into());
        self.retry = Some(Instant::now() + self.delay.next());
        None
    }

    fn committed(&mut self, pages: Pages) -> Round<Option<Settled>> {
        if pages.call().is_some() {
            self.phase = Phase::Ops(pages);
            Ok(None)
        } else {
            let proof = pages
                .finish(&self.item.work)
                .map_err(|_| Lost::Contradiction)?;
            Ok(Some(Settled::Committed(Box::new(proof))))
        }
    }

    fn unknown(&self, code: &str) -> Settled {
        Settled::Event(HostEvent::Unknown {
            edit: self.item.work.edit,
            code: code.into(),
        })
    }

    fn written(
        &mut self,
        result: io::Result<Option<Box<Writing>>>,
        reason: Option<Code>,
    ) -> Option<Settled> {
        match result {
            Err(_) => self.later(
                "ClientIo",
                if reason.is_some() {
                    Phase::Status
                } else {
                    Phase::Conflict
                },
            ),
            Ok(Some(w)) => {
                self.phase = Phase::Detail(w, reason.expect("only a receipt has pages"));
                None
            }
            Ok(None) => Some(match reason {
                Some(code) => Settled::Event(HostEvent::Refused {
                    edit: self.item.work.edit,
                    code,
                    then: Then::Draft,
                }),
                None => self.unknown("HostKeyChanged"),
            }),
        }
    }
}

async fn record(
    driver: &Driver,
    alarm: impl Future,
    write: impl FnOnce(&crate::Files) -> io::Result<Option<Box<Writing>>> + Send + 'static,
) -> Round<io::Result<Option<Box<Writing>>>> {
    let mut alarm = std::pin::pin!(alarm);
    let operation = async {
        driver
            .records
            .write(write)?
            .await
            .map_err(io::Error::other)?
    };
    // Only shutdown can detach an overdue local write.
    observe(&driver.hub, operation, false, |cx, slow| {
        slow || alarm.as_mut().poll(cx).is_ready()
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Files,
        backup::example,
        client,
        files::tests::Scratch,
        shell::tests::{begin, complete},
    };
    use deve_editor::Access;
    use std::{
        sync::mpsc,
        task::{Context, Waker},
        time::Duration,
    };
    use tokio::sync::oneshot;

    #[test]
    fn contradictory_request_is_held_only_in_its_original_namespace() {
        let tmp = Scratch::new();
        let b = example();
        let (client, driver) = client(b.repo, b.store, Files::open(&tmp.0).unwrap()).unwrap();
        let mut doc = begin(&client, false);
        doc.send(crate::shell::tests::edit(1)).unwrap();
        let item = driver.hub.orders.lock().unwrap().ready.pop_front().unwrap();
        let mut w = Open::new(item.freeze());
        w.invalidate();
        w.hello(b.key);
        assert!(w.held() && !w.ready(None));
        w.hello(SignerKey([99; 32]));
        assert!(matches!(w.phase, Phase::Unknown));
        complete(doc.close(vec![])).unwrap();
    }

    #[test]
    fn shutdown_waits_for_a_record_only_until_its_original_alarm() {
        for expires in [false, true] {
            let tmp = Scratch::new();
            let b = example();
            let files = Files::open(&tmp.0).unwrap();
            let (client, driver) = client(b.repo, b.store, files.clone()).unwrap();
            let (release, held) = mpsc::channel();
            let (ring, alarm) = oneshot::channel();
            let mut cx = Context::from_waker(Waker::noop());
            let mut pending = Box::pin(record(&driver, alarm, move |files| {
                held.recv_timeout(Duration::from_secs(15))
                    .map_err(io::Error::other)?;
                files.record(b.key, [2; 16], [3; 32], b"refused", None)
            }));
            assert!(pending.as_mut().poll(&mut cx).is_pending());
            client.shutdown();
            assert!(pending.as_mut().poll(&mut cx).is_pending());
            if expires {
                ring.send(()).unwrap();
                assert!(matches!(complete(pending), Err(Lost::RecordStopped)));
                assert!(files.rejected().unwrap().is_empty());
                release.send(()).unwrap();
            } else {
                release.send(()).unwrap();
                assert!(matches!(complete(pending), Ok(Ok(None))));
                assert_eq!(files.rejected().unwrap().len(), 1);
            }
            complete(driver.records.stop()).unwrap();
        }
    }

    #[test]
    fn stalled_record_warns_both_windows_and_shutdown_can_leave_it() {
        let tmp = Scratch::new();
        let b = example();
        let (client, driver) = client(b.repo, b.store, Files::open(&tmp.0).unwrap()).unwrap();
        let mut a = begin(&client, false);
        let mut b = begin(&client, true);
        let (entered, started) = mpsc::channel();
        let (release, held) = mpsc::channel();
        let (ring, alarm) = oneshot::channel();
        let mut cx = Context::from_waker(Waker::noop());
        let mut pending = Box::pin(record(&driver, alarm, move |_| {
            entered.send(()).unwrap();
            held.recv_timeout(Duration::from_secs(15))
                .map_err(io::Error::other)?;
            Ok(None)
        }));
        assert!(pending.as_mut().poll(&mut cx).is_pending());
        started.recv_timeout(Duration::from_secs(15)).unwrap();
        assert!(a.try_next().is_none() && b.try_next().is_none());
        ring.send(()).unwrap();
        assert!(pending.as_mut().poll(&mut cx).is_pending());
        for doc in [&mut a, &mut b] {
            assert!(
                matches!(doc.try_next(), Some(HostEvent::Access(Access::Paused(c))) if c.as_str() == "SlowAnswer")
            );
        }
        client.try_now();
        assert!(pending.as_mut().poll(&mut cx).is_pending());
        client.shutdown();
        assert!(matches!(
            pending.as_mut().poll(&mut cx),
            std::task::Poll::Ready(Err(Lost::RecordStopped))
        ));
        drop(pending);
        complete(a.close(vec![])).unwrap();
        complete(b.close(vec![])).unwrap();
        release.send(()).unwrap();
        complete(driver.records.stop()).unwrap();
    }
}
