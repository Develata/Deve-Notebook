//! One tree command at a time, even across a close and reopen. The
//! socket needs only the checked summary to ask for a lost receipt.
use super::{
    exchange,
    socket::{Lost, Round, Socket},
};
use crate::{
    Driver, TreeEntry, TreeState,
    files::Writing,
    policy::{Next, Pause},
    shell::Hub,
    submission::Frozen,
    tree::{Commands, Due, Route},
};
use deve_editor::Code;
use deve_model::{NodeId, wire::*};
use std::{collections::VecDeque, io};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::oneshot,
    time::Instant,
};

#[derive(Default)]
pub(super) struct TreeWork {
    active: Option<Current>,
    // A status reply may require a local record. Keep the reply until
    // the other questions have had their turn, before loading any bytes.
    records: VecDeque<Current>,
    next_question: Option<Instant>,
}

struct Current {
    row: Box<TreeEntry>,
    phase: Phase,
    loading: Option<oneshot::Receiver<io::Result<Frozen>>>,
    work: Option<Frozen>,
    delay: Pause,
    retry: Option<Instant>,
}

enum Phase {
    Status,
    Send,
    Parts,
    Record(Next),
    Detail(Box<Writing>, Code),
}

enum Step {
    Waiting,
    Again,
    Retire,
    Publish(TreeState),
}

impl TreeWork {
    // A late refusal can outlive both its stream and the open row.
    // Give it the turns needed for its record before becoming idle.
    pub fn recording(&self) -> bool {
        !self.records.is_empty() || self.active.as_ref().is_some_and(Current::recording)
    }

    pub fn until(&self) -> Option<Instant> {
        self.active
            .as_ref()
            .and_then(|w| w.retry)
            .or(self.next_question)
    }

    pub fn clicked(&mut self, hub: &Hub) -> Round<()> {
        if let Some(commands) = hub.commands.get() {
            if commands.needs_author() {
                return Err(Lost::Drop);
            }
            commands.prompt_questions();
        }
        self.next_question = None;
        for w in self.active.iter_mut().chain(self.records.front_mut()) {
            w.retry = None;
        }
        Ok(())
    }

    pub fn lost(&mut self, hub: &Hub) {
        // A known conflict needs a local record even if the next hello
        // finds a different host. It will never need a host call.
        self.records.retain(Current::conflict);
        if self.active.as_ref().is_some_and(Current::conflict) {
            self.records.push_front(self.active.take().unwrap());
        } else {
            self.release(hub);
        }
    }

    fn release(&mut self, hub: &Hub) {
        if let Some(mut w) = self.active.take() {
            w.release(hub);
        }
    }

    pub async fn turn<S: AsyncRead + AsyncWrite + Unpin>(
        &mut self,
        d: &Driver,
        socket: &mut Socket<S>,
        upload: &mut Option<RequestId>,
    ) -> Round<bool> {
        let hub = &d.hub;
        let Some(commands) = hub.commands.get() else {
            return Ok(false);
        };
        self.next_question = None;
        if self.active.is_none() {
            match commands.first(socket.peer.key, &hub.store) {
                Due::Idle | Due::Ready(_, Route::Send) | Due::Paused(_)
                    if !self.records.is_empty() && !commands.checking() =>
                {
                    self.active = self.records.pop_front();
                }
                Due::Idle | Due::Loading => return Ok(false),
                Due::Paused(at) => {
                    self.next_question = Some(at);
                    return Ok(false);
                }
                Due::Ready(row, route) => {
                    let phase = match route {
                        Route::End(state) => {
                            commands.finish(row.id, state);
                            return Ok(true);
                        }
                        Route::Status => Phase::Status,
                        Route::Send => Phase::Send,
                    };
                    self.active = Some(Current {
                        row,
                        phase,
                        loading: None,
                        work: None,
                        delay: Pause::default(),
                        retry: None,
                    });
                }
            }
        }
        let w = self.active.as_mut().unwrap();
        let id = w.row.id;
        let step = match w.turn(commands, d, socket, upload).await {
            Ok(step) => step,
            Err(Lost::Contradiction) => {
                if *upload == Some(id) {
                    *upload = None;
                }
                w.hold(commands, "ClientProtocol")
            }
            Err(lost) => return Err(lost),
        };
        match step {
            Step::Waiting => return Ok(false),
            Step::Again if w.recording() && w.work.is_none() && w.retry.is_none() => {
                // Only a matched status can get here. A refusal that
                // has started reading or writing keeps the single lane.
                debug_assert!(w.loading.is_none());
                self.records.push_back(self.active.take().unwrap());
                return Ok(true);
            }
            Step::Again => return Ok(true),
            Step::Publish(state) => commands.finish(id, state),
            Step::Retire => {}
        }
        self.release(hub);
        if *upload == Some(id) {
            // We cannot finish an abandoned upload or use its assembly
            // for a different request.
            return Err(Lost::Connection {
                code: "Reconnecting".into(),
                damage: false,
            });
        }
        Ok(true)
    }
}

impl Current {
    fn conflict(&self) -> bool {
        matches!(self.phase, Phase::Record(Next::RecordConflict))
    }

    fn recording(&self) -> bool {
        matches!(self.phase, Phase::Record(_) | Phase::Detail(..))
    }

    fn later(&mut self, commands: &Commands, phase: Phase, why: &str) -> Step {
        self.phase = phase;
        self.pause(commands, why)
    }

    fn pause(&mut self, commands: &Commands, why: &str) -> Step {
        self.retry = Some(Instant::now() + self.delay.next());
        commands.waiting(self.row.id, why.into());
        Step::Again
    }

    fn hold(&self, commands: &Commands, code: &str) -> Step {
        if self.row.state == TreeState::Abandoned {
            commands.defer(self.row.id, code.into());
            Step::Retire
        } else {
            Step::Publish(TreeState::Held(code.into()))
        }
    }

    fn release(&mut self, hub: &Hub) {
        let charged = match (self.loading.take(), self.work.take()) {
            (None, None) => 0,
            _ => self.row.size,
        };
        hub.orders.lock().unwrap().release_tree(charged);
        hub.wake.notify_one();
    }

    fn author(&self, commands: &Commands) -> Step {
        // Retire just the socket turn. A new hello will ask status
        // before reading these same request bytes from disk.
        commands.unbound(self.row.author);
        Step::Retire
    }

    /// Charge before reading. A worker wake, rather than a disk wait
    /// here, makes another turn runnable.
    fn prepare(&mut self, commands: &Commands, hub: &Hub) -> Option<Step> {
        if self.work.is_some() {
            return None;
        }
        let id = self.row.id;
        if self.loading.is_none() {
            if !hub.orders.lock().unwrap().tree(self.row.size) {
                commands.waiting(id, "ClientRequestsFull".into());
                return Some(Step::Waiting);
            }
            match commands.load(id) {
                Ok(rx) => self.loading = Some(rx),
                Err(_) => {
                    hub.orders.lock().unwrap().release_tree(self.row.size);
                    return Some(Step::Retire);
                }
            }
        }
        match self.loading.as_mut().unwrap().try_recv() {
            Err(oneshot::error::TryRecvError::Empty) => Some(Step::Waiting),
            Ok(Err(e)) if Commands::retry_read(&e) => {
                // No bytes were obtained. Keep the phase (including a
                // known rejection), but give the allowance back now.
                self.release(hub);
                Some(self.pause(commands, "ClientIo"))
            }
            Err(_) | Ok(Err(_)) => Some(Step::Retire),
            Ok(Ok(work)) => {
                self.loading = None;
                self.work = Some(work);
                None
            }
        }
    }

    async fn turn<S: AsyncRead + AsyncWrite + Unpin>(
        &mut self,
        commands: &Commands,
        driver: &Driver,
        socket: &mut Socket<S>,
        upload: &mut Option<RequestId>,
    ) -> Round<Step> {
        let id = self.row.id;
        // A receipt already matched to this command still wins, even
        // when the user has since stopped waiting.
        if !self.recording() && !commands.current(&self.row) {
            return Ok(Step::Retire);
        }
        if self.retry.is_some_and(|t| t > Instant::now()) {
            return Ok(Step::Waiting);
        }
        self.retry = None;
        if matches!(self.phase, Phase::Send | Phase::Parts)
            && socket.peer.author != Some(self.row.author)
        {
            return Ok(self.author(commands));
        }
        if matches!(self.phase, Phase::Send | Phase::Parts | Phase::Record(_))
            && let Some(step) = self.prepare(commands, &driver.hub)
        {
            return Ok(step);
        }
        let next = match std::mem::replace(&mut self.phase, Phase::Status) {
            Phase::Status => {
                let q = RequestStatus {
                    request_id: id,
                    digest: self.row.digest,
                };
                match exchange::status(socket, q).await? {
                    Ok(next) => {
                        commands.answered(id);
                        next
                    }
                    Err(code) if self.work.is_none() => {
                        commands.retry_question(&self.row, code.name().into());
                        return Ok(Step::Retire);
                    }
                    Err(code) => return Ok(self.later(commands, Phase::Status, code.name())),
                }
            }
            phase @ (Phase::Send | Phase::Parts) => {
                let work = self.work.as_ref().unwrap();
                let parts = matches!(phase, Phase::Parts);
                if (work.wide || parts) && upload.is_some_and(|other| other != id) {
                    self.phase = phase;
                    return Ok(Step::Waiting);
                }
                if !commands.current(&self.row) {
                    return Ok(Step::Retire);
                }
                let Some(next) = exchange::send(socket, work, upload, parts, || {}).await? else {
                    self.phase = Phase::Parts;
                    return Ok(Step::Again);
                };
                next
            }
            Phase::Record(next) => {
                let (io, reason) =
                    exchange::reject(driver, self.work.as_ref().unwrap(), next).await?;
                return Ok(self.written(commands, io, reason));
            }
            Phase::Detail(writing, reason) => {
                return Ok(match exchange::page(socket, driver, writing).await? {
                    Ok(io) => self.written(commands, io, Some(reason)),
                    Err(code) => self.later(commands, Phase::Status, code.name()),
                });
            }
        };
        Ok(match next {
            Next::Committed(r) => Step::Publish(TreeState::Done(committed(&self.row, &r)?)),
            Next::Record(_) => {
                self.phase = Phase::Record(next);
                Step::Again
            }
            Next::RecordConflict | Next::Hold(ErrorCode::RequestConflict) => {
                commands.conflict(id);
                self.phase = Phase::Record(Next::RecordConflict);
                Step::Again
            }
            Next::Send => match self.row.absent() {
                Route::End(state) => Step::Publish(state),
                // The rest of the startup questions have priority over
                // preparing a resend. The row now belongs to this hello.
                Route::Send if self.work.is_none() => Step::Retire,
                Route::Send => {
                    self.phase = Phase::Send;
                    Step::Again
                }
                Route::Status => unreachable!("just asked"),
            },
            Next::Status => Step::Again,
            Next::Retry(code) => self.later(commands, Phase::Send, code.name()),
            Next::Hold(ErrorCode::AuthorNotBound) => self.author(commands),
            Next::Hold(code) => self.hold(commands, code.name()),
            Next::Invalid => return Err(Lost::Contradiction),
            Next::Unknown => unreachable!("only a namespace change"),
        })
    }

    fn written(
        &mut self,
        commands: &Commands,
        result: io::Result<Option<Box<Writing>>>,
        reason: Option<Code>,
    ) -> Step {
        match result {
            Err(_) => self.later(
                commands,
                if reason.is_some() {
                    Phase::Status
                } else {
                    Phase::Record(Next::RecordConflict)
                },
                "ClientIo",
            ),
            Ok(Some(w)) => {
                self.phase = Phase::Detail(w, reason.expect("only a rejection has pages"));
                Step::Again
            }
            Ok(None) => Step::Publish(TreeState::Refused(
                reason.unwrap_or_else(|| "RequestConflict".into()),
            )),
        }
    }
}

/// The protocol already matched repo, key, request ID and digest. Also
/// check the action-specific shape before publishing a result to the user.
fn committed(row: &TreeEntry, r: &Receipt) -> Round<NodeId> {
    let detail = &r.detail.as_ref().ok_or(Lost::Contradiction)?.0;
    match (row.command.target(), r.detail_tag, r.ops.as_slice()) {
        (Some(node), 0, [_]) | (Some(node), 1, []) if detail.is_empty() => Ok(node),
        (None, 2, [op]) if detail.as_slice() == op.op.0 && !NodeId(op.op.0).is_reserved() => {
            Ok(NodeId(op.op.0))
        }
        _ => Err(Lost::Contradiction),
    }
}

#[test]
fn waiting_for_an_author_does_not_tie_up_the_allowance_or_an_idle_socket() {
    crate::tree::with_given(|hub, row| {
        let commands = hub.commands.get().unwrap();
        assert!(commands.busy());
        assert!(hub.orders.lock().unwrap().tree(row.size));
        let work = crate::shell::tests::complete(commands.load(row.id).unwrap())
            .unwrap()
            .unwrap();
        let mut w = Current {
            row,
            phase: Phase::Send,
            loading: None,
            work: Some(work),
            delay: Pause::default(),
            retry: None,
        };
        assert!(matches!(w.author(commands), Step::Retire));
        w.release(hub);
        assert!(matches!(TreeWork::default().clicked(hub), Err(Lost::Drop)));
        assert_eq!(hub.orders.lock().unwrap().charged(), 0);
        assert!(w.work.is_none());
        assert!(!commands.busy());
        assert!(!commands.checking());
        assert!(matches!(commands.first(w.row.key, &hub.store), Due::Idle));
        commands.connected();
        assert!(commands.busy());
        assert!(matches!(
            commands.first(w.row.key, &hub.store),
            Due::Ready(_, Route::Status)
        ));
    });
}

#[test]
fn a_read_pause_releases_bytes_but_keeps_the_conflict() {
    crate::tree::with_given(|hub, row| {
        let commands = hub.commands.get().unwrap();
        assert!(hub.orders.lock().unwrap().tree(row.size));
        let (send, received) = oneshot::channel();
        assert!(send.send(Err(io::ErrorKind::NotFound.into())).is_ok());
        let mut w = Current {
            row,
            phase: Phase::Record(Next::RecordConflict),
            loading: Some(received),
            work: None,
            delay: Pause::default(),
            retry: None,
        };
        assert!(matches!(w.prepare(commands, hub), Some(Step::Again)));
        assert!(matches!(w.phase, Phase::Record(Next::RecordConflict)));
        assert!(w.retry.is_some() && w.loading.is_none());
        assert_eq!(hub.orders.lock().unwrap().charged(), 0);
    });
}

#[test]
fn clicks_resume_every_tree_phase() {
    crate::tree::with_given(|hub, row| {
        for phase in [
            Phase::Send,
            Phase::Parts,
            Phase::Status,
            Phase::Record(Next::RecordConflict),
        ] {
            let mut tree = TreeWork::default();
            let mut w = Current {
                row: row.clone(),
                phase,
                loading: None,
                work: None,
                delay: Pause::default(),
                retry: None,
            };
            w.pause(hub.commands.get().unwrap(), "ClientIo");
            tree.active = Some(w);
            assert!(tree.until().is_some());
            assert!(tree.clicked(hub).is_ok());
            assert!(tree.until().is_none());
        }
    });
}

#[test]
fn clicking_a_status_never_skips_the_question() {
    crate::tree::with_given(|hub, row| {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .start_paused(true)
            .build()
            .unwrap()
            .block_on(async {
                let commands = hub.commands.get().unwrap();
                commands.connected();
                commands.retry_question(&row, "ResourceExhausted:Versions".into());
                let Due::Paused(at) = commands.first(row.key, &row.store) else {
                    panic!("no pause")
                };
                let mut tree = TreeWork {
                    next_question: Some(at),
                    ..Default::default()
                };
                assert!(tree.clicked(hub).is_ok());
                assert!(!commands.checking());
                assert!(tree.until().is_none());
                assert!(matches!(
                    commands.first(row.key, &row.store),
                    Due::Ready(_, Route::Status)
                ));
            });
    });
}

#[test]
fn a_queued_conflict_needs_no_more_status_even_after_two_losses() {
    crate::tree::with_given(|hub, row| {
        let commands = hub.commands.get().unwrap();
        commands.conflict(row.id);
        let mut tree = TreeWork::default();
        let id = row.id;
        let key = row.key;
        tree.records.push_back(Current {
            row,
            phase: Phase::Record(Next::RecordConflict),
            loading: None,
            work: None,
            delay: Pause::default(),
            retry: None,
        });
        for _ in 0..2 {
            tree.lost(hub);
            commands.connected();
            assert!(tree.recording());
            assert_eq!(tree.records.front().unwrap().row.id, id);
            assert!(!commands.checking());
            assert!(matches!(commands.first(key, &hub.store), Due::Idle));
        }
    });
}
