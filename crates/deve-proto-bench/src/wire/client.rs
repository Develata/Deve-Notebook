//! One client of a run: a connection that sends its generator's drafts as
//! commands, one in flight, and for a person also watches hot documents. An
//! agent's connection also carries what runs beside the typing.

use super::{
    background::{ColdOpen, Entry, Opened},
    board::{Board, Open},
};
use crate::spike2::{
    base::{self, Feedback, Head},
    load::{self, Action, Base, Ctx, Draft, GenReport},
    production::plan::request_id,
    shared::{Class, OpMeta, Shared, Snapshot},
};
use anyhow::{Context, Result, anyhow, bail, ensure};
use deve_model::{
    ActorId, BranchId, DocId, OpId, RepoId, SignerKey,
    request::{CommandBase, RequestForm, RequestV1},
    wire::*,
};
use deve_protocol::{
    client::{Client, Content, Event, Installable, Response},
    limits::HostLimits,
};
use ropey::Rope;
use std::{
    collections::{BTreeMap, HashMap},
    future::Future,
    path::PathBuf,
    pin::pin,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    task::Poll,
    time::{Duration, Instant},
};
use tokio::{net::UnixStream, sync::mpsc};

/// How often an idle connection looks at the run's flags.
const TICK: Duration = Duration::from_millis(20);
/// How long a connection waits for the host to take it.
const CONNECT: Duration = Duration::from_secs(120);

/// The host a run talks to.
#[derive(Clone)]
pub(super) struct Target {
    pub socket: PathBuf,
    pub repo: RepoId,
    pub instance: Vec<u8>,
    /// Whom the driver's device key makes the host's sessions.
    pub author: ActorId,
}

/// A connection that has said `hello`.
pub(super) struct Connected {
    pub client: Client<UnixStream>,
    pub author: ActorId,
    pub host_key: SignerKey,
    pub limits: Limits,
    /// The process that listens on the socket, where the system names it.
    pub peer: Option<i32>,
}

pub(super) async fn hello(target: &Target) -> Result<Connected> {
    let io = UnixStream::connect(&target.socket).await?;
    let peer = io.peer_cred()?.pid();
    let instance = Bytes(target.instance.clone());
    let mut client =
        Client::connect(io, &HostLimits::default(), target.repo, instance.clone()).await?;
    let call = Call::Hello(Hello {
        version: 1,
        client: ClientInfo {
            name: "deve-wire".into(),
            version: env!("CARGO_PKG_VERSION").into(),
        },
        required_capabilities: Default::default(),
        repo: target.repo,
        instance,
        descriptor: None,
    });
    let (author, host_key, limits) = match client.call(&call).await? {
        Response::Result(Reply::Hello(h)) => (h.author, h.host_key, h.limits),
        other => bail!("hello: {other:?}"),
    };
    Ok(Connected {
        client,
        author: author.context("the host's sessions have no author")?,
        host_key,
        limits,
        peer,
    })
}

/// [`hello`], again until the host takes it: it may still be starting, or not
/// have freed the slot of a connection just closed.
pub(super) async fn connect(target: &Target) -> Result<Connected> {
    let end = Instant::now() + CONNECT;
    loop {
        match tokio::time::timeout_at(end.into(), hello(target)).await {
            Ok(Ok(connected)) => return Ok(connected),
            Ok(Err(e)) if Instant::now() >= end => return Err(e.context("connecting")),
            Ok(Err(_)) => tokio::time::sleep(Duration::from_millis(50)).await,
            Err(_) => bail!("connecting: no answer"),
        }
    }
}

/// A watched document as the pushes built it.
pub(super) struct Watched {
    pub hot: usize,
    pub text: Rope,
    pub heads: Vec<OpId>,
}

impl Watched {
    /// Installs one snapshot or commit, and gives the ops its inserts name.
    fn apply(&mut self, done: &Installable) -> Result<Vec<OpId>> {
        let mut inserted = Vec::new();
        match &done.content {
            Content::Snapshot(parts) => {
                self.text = Rope::new();
                for part in parts {
                    let SnapshotContent::Text(slice) = part else {
                        bail!("a tree in a document's snapshot");
                    };
                    self.text.insert(self.text.len_chars(), &slice.text);
                }
            }
            Content::Commit(changes) => {
                for change in changes {
                    let ChangeContent::Text(edits) = change else {
                        bail!("a tree change in a document's commit");
                    };
                    for edit in edits {
                        match edit {
                            TextChange::Insert(i) => {
                                let at = i.pos as usize;
                                ensure!(at <= self.text.len_chars(), "an insert past the end");
                                self.text.insert(at, &i.text);
                                inserted.push(i.op);
                            }
                            TextChange::Delete(d) => {
                                let at = d.pos as usize;
                                let end = at + d.len as usize;
                                ensure!(end <= self.text.len_chars(), "a delete past the end");
                                self.text.remove(at..end);
                            }
                        }
                    }
                }
            }
        }
        self.heads = done
            .version
            .heads
            .clone()
            .context("a version over 64 heads came without them")?;
        Ok(inserted)
    }
}

/// Opens `doc` on `client` and installs its snapshot. Commits of earlier
/// subscriptions that arrive meanwhile are applied too.
pub(super) async fn open(
    client: &mut Client<UnixStream>,
    watched: &mut HashMap<u32, Watched>,
    hot: usize,
    doc: DocId,
    window_bytes: u32,
) -> Result<u32> {
    let call = Call::StreamOpen(StreamOpen {
        branch: BranchId::MAIN,
        scope: Scope::Doc(doc),
        window_bytes,
    });
    let subscription = match client.call(&call).await? {
        Response::Result(Reply::StreamOpen(s)) => s.subscription,
        other => bail!("stream.open: {other:?}"),
    };
    watched.insert(
        subscription,
        Watched {
            hot,
            text: Rope::new(),
            heads: Vec::new(),
        },
    );
    // The host ends a stream it cannot feed, so this ends.
    loop {
        let done = match client.next_event().await? {
            Event::Installable(done) => done,
            Event::Reset { code, limit, .. } => {
                bail!("the watched document cannot be watched: {code:?} {limit:?}")
            }
        };
        let id = done.subscription;
        let doc = watched.get_mut(&id).context("an unknown subscription")?;
        doc.apply(&done)?;
        installed(client, &done).await?;
        if id == subscription {
            return Ok(subscription);
        }
    }
}

/// The version `doc` is at: its snapshot is installed and the stream closed.
pub(super) async fn heads(host: &mut Connected, doc: DocId) -> Result<Vec<OpId>> {
    let window = host.limits.window_min_bytes;
    // Its own map: the caller's connection watches nothing else.
    let mut fresh = HashMap::new();
    let subscription = open(&mut host.client, &mut fresh, usize::MAX, doc, window).await?;
    let close = Call::StreamClose(StreamClose { subscription });
    if let Response::Error(e) = host.client.call(&close).await? {
        bail!("stream.close: {e:?}");
    }
    let opened = fresh
        .remove(&subscription)
        .context("a document that was opened")?;
    Ok(opened.heads)
}

async fn installed(client: &mut Client<UnixStream>, done: &Installable) -> Result<()> {
    match client.installed(done).await? {
        Response::Result(_) => Ok(()),
        Response::Error(e) => Err(anyhow!("stream.ack: {e:?}")),
    }
}

/// What a connection is handed to do, in the order it was handed over.
pub(super) enum Job {
    /// A draft of its generator's.
    Command(OpMeta, Box<Draft<u32>>),
    Cold(ColdOpen),
    Entry(Entry),
}

/// The generator's side of a connection.
pub(super) struct Drafts {
    pub tx: mpsc::UnboundedSender<Job>,
    pub feedback: Arc<Mutex<Feedback>>,
}

impl load::Sender for Drafts {
    type Head = u32;
    const SIGNED: bool = false;
    fn refresh(&self, head: Option<u32>) -> bool {
        self.feedback.lock().expect("feedback").refresh(head)
    }
    fn corrected_len(&self, head: u32) -> Option<u32> {
        self.feedback.lock().expect("feedback").corrected_len(head)
    }
    fn submit(
        &self,
        ctx: &Ctx,
        _: &crate::spike2::ids::Writer,
        mut draft: Draft<u32>,
        r: &mut GenReport,
    ) -> Option<u32> {
        if let Base::Block(snapshot) = &draft.base {
            draft.base = Base::Published(snapshot.frontier.clone());
        }
        let meta = load::stamp(draft.scheduled, draft.woke, draft.seq, draft.class, r);
        if self.tx.send(Job::Command(meta, Box::new(draft))).is_err() {
            let why = format!("{}: its connection ended", r.label);
            ctx.shared.fail(why.clone());
            r.incomplete = Some(why);
            return None;
        }
        Some(meta.seq)
    }
}

/// The name a class has in the artifact.
pub(super) fn class_name(class: Class) -> &'static str {
    match class {
        Class::Keystroke => "keystroke",
        Class::Undo => "undo",
        Class::Redo => "redo",
        Class::AgentBlock => "agent_block",
        Class::LongBranch => "agent_long_branch",
        Class::AgentEdit => "agent_edit",
        Class::Import(_) => "import",
    }
}

/// One answered command.
pub(super) struct Answered {
    pub class: Class,
    pub scheduled: Instant,
    pub from_scheduled_ns: u64,
    pub from_sent_ns: u64,
    /// From the generator's hand to the socket: behind the call in flight.
    pub wait_ns: u64,
    /// Whether the command committed: a refusal is quick and commits nothing.
    pub committed: bool,
}

/// What one connection saw.
#[derive(Default)]
pub(super) struct Tally {
    pub answered: Vec<Answered>,
    pub committed: u64,
    /// Refused with `BaseConflict`, by its reason.
    pub conflicts: BTreeMap<String, u64>,
    pub empty_undo: u64,
    /// Redos not sent, their undo having been refused.
    pub redo_without_target: u64,
    pub rebased: u64,
    pub corrected: u64,
    /// Commands whose base is not the newest published version of the document.
    pub stale: u64,
    pub multi_head: u64,
    /// Answers that fail the run.
    pub findings: Vec<String>,
    /// The cold documents this connection opened.
    pub cold: Vec<Opened>,
    /// How a watching connection reached the streams' tip after `done`.
    pub catch_up: Option<CatchUp>,
}

/// A watching connection's backlog at `done`, as far as it was cleared.
#[derive(Clone, Copy, Default)]
pub(super) struct CatchUp {
    pub watched: usize,
    /// Watched documents not at the tip at `done`; none until the tip was read.
    pub behind_at_done: Option<usize>,
    /// Pushes received after `done`, until all were at the tip.
    pub pushes: u64,
    /// From `done` to all at the tip; none if the run failed first.
    pub ns: Option<u64>,
}

/// Each hot document's version after `done`, its heads sorted: what the
/// watchers have to reach.
pub(super) type Tip = Arc<OnceLock<Vec<Vec<OpId>>>>;

enum Outcome {
    Committed(OpId),
    Refused(String),
}

/// One client's connection during the load.
pub(super) struct Connection {
    pub index: u16,
    pub host: Connected,
    pub watched: HashMap<u32, Watched>,
    pub feedback: Arc<Mutex<Feedback>>,
    pub tip: Option<Head>,
    pub tally: Tally,
}

/// What every connection of a run shares.
#[derive(Clone)]
pub(super) struct Run {
    pub shared: Arc<Shared>,
    pub board: Arc<Board>,
    pub hot: Arc<Vec<DocId>>,
    pub repo: RepoId,
    pub seed: u64,
    /// Set once every draft is sent and every commit published. A commit is
    /// published by its first viewer push: the streams may be behind still.
    pub done: Arc<AtomicBool>,
    pub tip: Tip,
    /// The connection that reads the tip. It watches nothing.
    pub tip_reader: u16,
}

impl Connection {
    /// Does its jobs and installs the pushes until the run is done. A failed
    /// run drops whatever call is waiting: one that is never answered would
    /// else keep the thread, and with it the artifact, for ever.
    pub async fn serve(
        &mut self,
        run: &Run,
        jobs: &mut mpsc::UnboundedReceiver<Job>,
    ) -> Result<()> {
        let shared = run.shared.clone();
        let mut served = pin!(self.work(run, jobs));
        let mut failed = pin!(async move {
            while !shared.is_failed() {
                tokio::time::sleep(TICK).await;
            }
        });
        std::future::poll_fn(|cx| match served.as_mut().poll(cx) {
            Poll::Ready(served) => Poll::Ready(served),
            Poll::Pending => failed.as_mut().poll(cx).map(Ok),
        })
        .await
    }

    async fn work(&mut self, run: &Run, jobs: &mut mpsc::UnboundedReceiver<Job>) -> Result<()> {
        let mut open = true;
        let mut job = None;
        while !run.shared.is_failed() {
            // Before `event_or`, which would first send what it owes.
            if job.is_none() && open {
                match jobs.try_recv() {
                    Ok(next) => job = Some(next),
                    Err(mpsc::error::TryRecvError::Disconnected) => open = false,
                    Err(mpsc::error::TryRecvError::Empty) => {}
                }
            }
            if let Some(next) = job.take() {
                match next {
                    Job::Command(meta, draft) => self.send(run, meta, *draft).await?,
                    Job::Cold(open) => self.cold_open(open).await?,
                    Job::Entry(entry) => self.submit(run, entry).await?,
                }
                self.drain(run).await?;
                continue;
            }
            if !open && run.done.load(Ordering::SeqCst) {
                break;
            }
            let mut tick = pin!(tokio::time::sleep(TICK));
            let stop = std::future::poll_fn(|cx| {
                if open && let Poll::Ready(next) = jobs.poll_recv(cx) {
                    match next {
                        Some(next) => job = Some(next),
                        None => open = false,
                    }
                    return Poll::Ready(());
                }
                tick.as_mut().poll(cx)
            });
            if let Some(event) = self.host.client.event_or(stop).await? {
                self.apply(run, event, false).await?;
                self.drain(run).await?;
            }
        }
        if run.shared.is_failed() {
            Ok(())
        } else if self.index == run.tip_reader {
            self.read_tip(run).await
        } else if self.watched.is_empty() {
            Ok(())
        } else {
            self.catch_up(run).await
        }
    }

    /// Reads where each hot document ended, for the watchers.
    async fn read_tip(&mut self, run: &Run) -> Result<()> {
        ensure!(
            self.watched.is_empty(),
            "the tip's reader watches documents"
        );
        let mut tip = Vec::with_capacity(run.hot.len());
        for &doc in run.hot.iter() {
            let mut version = heads(&mut self.host, doc).await?;
            version.sort();
            tip.push(version);
        }
        ensure!(run.tip.set(tip).is_ok(), "the tip was read twice");
        Ok(())
    }

    /// Reads pushes until every watched document is at the tip. Not until the
    /// stream is quiet, which a long write also makes it. The run's settle
    /// deadline bounds the wait.
    async fn catch_up(&mut self, run: &Run) -> Result<()> {
        let done = Instant::now();
        let sorted = |heads: &[OpId]| {
            let mut heads = heads.to_vec();
            heads.sort();
            heads
        };
        let at_done: Vec<(usize, Vec<OpId>)> = self
            .watched
            .values()
            .map(|w| (w.hot, sorted(&w.heads)))
            .collect();
        let mut catch = CatchUp {
            watched: at_done.len(),
            ..CatchUp::default()
        };
        loop {
            if let Some(tip) = run.tip.get() {
                let behind = at_done.iter().filter(|(h, v)| *v != tip[*h]).count();
                catch.behind_at_done = Some(behind);
                if self
                    .watched
                    .values()
                    .all(|w| sorted(&w.heads) == tip[w.hot])
                {
                    catch.ns = Some(done.elapsed().as_nanos() as u64);
                    self.tally.catch_up = Some(catch);
                    return Ok(());
                }
            }
            // Kept as it goes: a run that fails here says how far it got.
            self.tally.catch_up = Some(catch);
            let tick = pin!(tokio::time::sleep(TICK));
            if let Some(event) = self.host.client.event_or(tick).await? {
                self.apply(run, event, false).await?;
                catch.pushes += 1;
            }
        }
    }

    /// Installs what arrived during a call, an install being one, and pays what
    /// the streams are owed. Its samples are marked as behind that call.
    async fn drain(&mut self, run: &Run) -> Result<()> {
        while let Some(event) = self.host.client.event_or(std::future::ready(())).await? {
            self.apply(run, event, true).await?;
        }
        Ok(())
    }

    pub(super) async fn apply(&mut self, run: &Run, event: Event, behind_call: bool) -> Result<()> {
        let at = Instant::now();
        let done = match event {
            Event::Installable(done) => done,
            Event::Reset { code, limit, .. } => bail!("a stream was reset: {code:?} {limit:?}"),
        };
        let watched = self
            .watched
            .get_mut(&done.subscription)
            .context("an unknown subscription")?;
        let inserted = watched.apply(&done)?;
        let shared = &run.shared;
        shared.hot[watched.hot].lock().expect("hot view").publish(
            Snapshot {
                #[cfg(feature = "engine")]
                text: None,
                at,
                frontier: Arc::new(watched.heads.clone()),
                len: watched.text.len_chars() as u32,
            },
            shared.clock.warm_end,
        );
        // A commit's op is a head of the version the commit made, whatever its
        // kind; an insert names it too.
        for &op in watched.heads.iter().chain(&inserted) {
            run.board.published(shared, op, at, behind_call);
        }
        installed(&mut self.host.client, &done).await
    }

    pub(super) async fn send(
        &mut self,
        run: &Run,
        meta: OpMeta,
        mut draft: Draft<u32>,
    ) -> Result<()> {
        let h = draft.hot;
        let live = run.shared.hot[h].lock().expect("hot view").current.clone();
        let based = base::based(
            self.tip.as_ref(),
            h,
            &draft.base,
            (&live.frontier, live.len),
        )?;
        let rebased = based.origin == base::Origin::Rebased;
        self.tally.rebased += u64::from(rebased);
        self.tally.stale += u64::from(!based.parents.iter().eq(live.frontier.iter()));
        self.tally.multi_head += u64::from(based.parents.len() > 1);
        let mut corrected = based.len;
        if let Some(len) = corrected {
            self.tally.corrected += u64::from(!rebased);
            corrected = base::fit(&mut draft.action, len)?;
        }
        let mut target = None;
        if let Action::Redo(seq) = draft.action {
            target = base::head(self.tip.as_ref(), seq, h)?.id;
            if target.is_none() {
                self.tally.redo_without_target += 1;
                self.settled(run, meta, h, None, corrected);
                return Ok(());
            }
        }
        let request = RequestV1::command(
            run.repo,
            self.host.author,
            base::command(
                run.hot[h],
                CommandBase {
                    branch: BranchId::MAIN,
                    base: based.parents,
                    intent: draft.intent,
                },
                &draft.action,
                target,
                None,
            )?,
        )?;
        let digest = request.digest();
        let RequestForm::Command(command) = request.form else {
            bail!("a command");
        };
        let call = Call::Command(CommandCall {
            creating_key: self.host.host_key,
            request_id: request_id(run.seed, self.index, meta.seq),
            digest,
            repo: run.repo,
            method_version: 1,
            command,
        });
        let sent = Instant::now();
        let outcome = match self.host.client.call(&call).await? {
            Response::Result(Reply::Command(answer)) => match answer.outcome {
                WriteOutcome::Receipt(r) => {
                    ensure!(r.digest == digest, "a receipt of another request");
                    match r.state {
                        ReceiptState::Committed => {
                            ensure!(
                                r.op_count == 1 && r.ops.len() == 1 && r.ops[0].new,
                                "a command committed other than one new op"
                            );
                            Outcome::Committed(r.ops[0].op)
                        }
                        ReceiptState::Rejected(rejection) => {
                            Outcome::Refused(rejection.code.name().to_string())
                        }
                    }
                }
                WriteOutcome::Waiting(w) => Outcome::Refused(format!("waiting for {}", w.count)),
            },
            Response::Result(other) => bail!("a command answered {other:?}"),
            Response::Error(e) => Outcome::Refused(format!("{:?}", e.code())),
        };
        let returned = Instant::now();
        self.tally.answered.push(Answered {
            class: meta.class,
            scheduled: meta.scheduled,
            from_scheduled_ns: ns(returned, meta.scheduled),
            from_sent_ns: ns(returned, sent),
            wait_ns: ns(sent, meta.sent),
            committed: matches!(outcome, Outcome::Committed(_)),
        });
        match outcome {
            Outcome::Committed(op) => {
                self.tally.committed += 1;
                self.note(meta, h, Some(op), corrected);
                let open = Open {
                    client: self.index,
                    class: meta.class,
                    scheduled: meta.scheduled,
                    sent,
                };
                run.board.committed(&run.shared, op, open);
            }
            Outcome::Refused(code) => {
                if let Some(reason) = code.strip_prefix("BaseConflict:") {
                    *self.tally.conflicts.entry(reason.to_string()).or_default() += 1;
                } else if code == "EmptyUndo" && meta.class == Class::Undo {
                    self.tally.empty_undo += 1;
                } else {
                    self.tally.findings.push(format!(
                        "client {} command {} ({}): {code}",
                        self.index,
                        meta.seq,
                        class_name(meta.class)
                    ));
                }
                self.settled(run, meta, h, None, corrected);
            }
        }
        Ok(())
    }

    fn note(&mut self, meta: OpMeta, hot: usize, id: Option<OpId>, corrected: Option<u32>) {
        base::answered(
            &mut self.tip,
            &self.feedback,
            meta.class,
            Head {
                seq: meta.seq,
                hot,
                id,
                returned: Instant::now(),
                corrected,
            },
        );
    }

    /// A command that committed nothing: there is nothing to wait for.
    fn settled(
        &mut self,
        run: &Run,
        meta: OpMeta,
        hot: usize,
        id: Option<OpId>,
        corrected: Option<u32>,
    ) {
        self.note(meta, hot, id, corrected);
        run.shared.resolved[usize::from(self.index)].fetch_add(1, Ordering::SeqCst);
    }
}

pub(super) fn ns(at: Instant, since: Instant) -> u64 {
    at.saturating_duration_since(since).as_nanos() as u64
}
