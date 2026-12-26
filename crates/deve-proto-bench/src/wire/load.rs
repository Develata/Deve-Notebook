//! Run A: spike 2's people and agents write through the host, the people
//! watching the hot documents, and one artifact says what it took.

use super::{
    artifact::{self, cgroup},
    background::{self, ENTRY_BYTES, ENTRY_FRAMES, Imported},
    board::{Board, Viewed},
    client::{self, Answered, Connection, Drafts, Job, Run, Tally, Target, Watched, class_name},
    joint::Joint,
    process::{self, Host, Layout, Memory, Setup},
    stress,
};
use crate::{
    args::Args,
    spike2::{
        base::Feedback,
        corpus::{ImportSection, SetupMeta, parse_hex32, sha256_file},
        harness::{RunParams, default_import_at},
        ids::Repo,
        load::{self, Ctx, GenReport},
        shared::Shared,
        worker,
    },
    stats::percentiles,
};
use anyhow::{Context, Result, anyhow, bail, ensure};
use deve_model::{DocId, NodeId, OpId, RepoId, wire::*};
use deve_protocol::client::Response;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    future::Future,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc as std_mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

/// How long after the window the last commands may take to be answered and
/// published.
const SETTLE: Duration = Duration::from_secs(60);
/// The period of the host's memory samples.
const SAMPLE: Duration = Duration::from_millis(100);
/// How long a connection may take to watch its documents, and the check of
/// them at the end: a hang guard.
const STEP: Duration = Duration::from_secs(300);

/// `step`, or an error after [`STEP`]: a push that never comes would
/// otherwise hold the run for ever.
pub(super) async fn bounded<T>(step: impl Future<Output = Result<T>>) -> Result<T> {
    tokio::time::timeout(STEP, step)
        .await
        .context("no end within the step's bound")?
}

/// The load of one run.
struct Plan {
    params: RunParams,
    smoke: bool,
    people: usize,
    agents: usize,
    /// The container's memory and the line the host's peak is judged by.
    memory_limit: Option<u64>,
    peak_line: Option<u64>,
    /// How long after the window the last answers may take.
    settle: Duration,
}

impl Plan {
    fn from(args: &Args) -> Result<Self> {
        let smoke = args.switch("smoke");
        let mut params = RunParams::plan(0);
        params.import_at_s = Vec::new();
        if smoke {
            params.warmup_secs = 2.;
            params.minutes = 0.4;
            params.burst_keys = (12, 20);
            params.undo_p = 1.;
            params.redo_p = 1.;
            params.long_branch_every_s = 8.;
        }
        params.warmup_secs = args.num("warmup-secs", params.warmup_secs)?;
        params.minutes = args.num("minutes", params.minutes)?;
        params.people = args.num("people", params.people)?;
        params.agents = args.num("agents", params.agents)?;
        let bytes = |key: &str| -> Result<Option<u64>> {
            args.get(key)
                .map(|v| v.parse().with_context(|| format!("--{key} is not bytes")))
                .transpose()
        };
        let (people, agents) = (params.people, params.agents);
        ensure!(people > 0, "a person has to watch the documents");
        ensure!(
            agents > 0,
            "an agent's connection carries the cold opens and the imports"
        );
        Ok(Self {
            params,
            smoke,
            people,
            agents,
            memory_limit: bytes("memory-limit")?,
            peak_line: bytes("peak-line")?,
            settle: Duration::from_secs(args.num("settle-secs", SETTLE.as_secs())?),
        })
    }

    fn scale(&self, planned_corpus: bool) -> &'static str {
        let full = RunParams::plan(0);
        if self.smoke {
            "smoke"
        } else if planned_corpus
            && (self.people, self.agents) == (full.people, full.agents)
            && self.params.warmup_secs == full.warmup_secs
            && self.params.minutes == full.minutes
        {
            "full"
        } else {
            "other"
        }
    }
}

/// Whether the host's peak stayed within the line the run was given.
fn peak_line_verdict(line: Option<u64>, peak: Option<u64>) -> &'static str {
    match line.zip(peak) {
        Some((line, peak)) if peak <= line => "passed",
        Some(_) => "missed",
        None => "not judged",
    }
}

/// What a connection reports once it watches its documents.
type Initial = Result<Vec<(usize, Vec<OpId>, u32)>>;

/// What a connection ends with.
struct Ended {
    index: u16,
    tally: Tally,
    watched: HashMap<u32, Watched>,
}

/// Keep the same sockets, streams and runtimes after the final catch-up.
/// Waiting for the unlock *before* catch-up would hide subscriber lag.
struct SeatAtRest {
    host: client::Connected,
    runtime: tokio::runtime::Runtime,
}

fn still_connected(seats: &mut [SeatAtRest], target: &Target, expected: usize) -> Result<usize> {
    ensure!(seats.len() == expected, "some clients did not settle");
    for seat in &mut *seats {
        seat.runtime.block_on(bounded(async {
            let call = Call::RepoStatus(Empty {});
            let response = seat.host.client.call(&call).await?;
            ensure!(
                matches!(response, Response::Result(Reply::RepoStatus(status))
                if status.repo == target.repo && status.instance.0 == target.instance
                   && status.state == RepoState::Initialized),
                "a workload connection lost the host"
            );
            Ok(())
        }))?;
    }
    Ok(seats.len())
}

struct Client {
    start: std_mpsc::Sender<Run>,
    drafts: mpsc::UnboundedSender<Job>,
    feedback: Arc<Mutex<Feedback>>,
    thread: thread::JoinHandle<Result<(Ended, SeatAtRest)>>,
}

struct Seat {
    index: u16,
    target: Target,
    /// The hot documents this client watches: their indices and ids.
    watches: Vec<(usize, DocId)>,
    start: std_mpsc::Receiver<Run>,
    jobs: mpsc::UnboundedReceiver<Job>,
    feedback: Arc<Mutex<Feedback>>,
}

async fn attend(seat: &mut Seat, ready: &std_mpsc::Sender<(u16, Initial)>) -> Result<Connection> {
    let mut host = client::connect(&seat.target).await?;
    // An undo names its author, and every client is the host's one.
    ensure!(
        host.author == seat.target.author,
        "the host writes as another author than the driver's key"
    );
    let mut watched = HashMap::new();
    let window = host.limits.window_min_bytes;
    for &(hot, doc) in &seat.watches {
        client::open(&mut host.client, &mut watched, hot, doc, window).await?;
    }
    let initial = watched
        .values()
        .map(|w| (w.hot, w.heads.clone(), w.text.len_chars() as u32))
        .collect();
    let _ = ready.send((seat.index, Ok(initial)));
    Ok(Connection {
        index: seat.index,
        host,
        watched,
        feedback: seat.feedback.clone(),
        tip: None,
        tally: Tally::default(),
    })
}

/// The thread of one connection, with a runtime of its own.
fn connection(
    mut seat: Seat,
    ready: std_mpsc::Sender<(u16, Initial)>,
) -> Result<(Ended, SeatAtRest)> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let mut connection = match runtime.block_on(bounded(attend(&mut seat, &ready))) {
        Ok(connection) => connection,
        Err(e) => {
            let why = format!("{e:#}");
            let _ = ready.send((seat.index, Err(e)));
            bail!(why);
        }
    };
    // Gone if another connection never got this far.
    let Ok(run) = seat.start.recv() else {
        bail!("the run did not start");
    };
    if let Err(e) = runtime.block_on(connection.serve(&run, &mut seat.jobs)) {
        // The run fails, and what this connection measured stays.
        run.shared
            .fail(format!("client {}: {e:#}", connection.index));
    }
    Ok((
        Ended {
            index: connection.index,
            tally: connection.tally,
            watched: connection.watched,
        },
        SeatAtRest {
            host: connection.host,
            runtime,
        },
    ))
}

/// The connections, and each hot document's heads and length as they opened it.
type Opened = (Vec<Client>, Vec<(Vec<OpId>, u32)>);

fn open_clients(plan: &Plan, target: &Target, hot: &[DocId]) -> Result<Opened> {
    let (ready, readied) = std_mpsc::channel();
    let mut clients = Vec::new();
    for index in 0..plan.people + plan.agents {
        let (start, started) = std_mpsc::channel();
        let (drafts, jobs) = mpsc::unbounded_channel();
        let feedback = Arc::new(Mutex::new(Feedback::default()));
        let watches = hot
            .iter()
            .enumerate()
            .filter(|(h, _)| index < plan.people && h % plan.people == index)
            .map(|(h, &doc)| (h, doc))
            .collect();
        let seat = Seat {
            index: index as u16,
            target: target.clone(),
            watches,
            start: started,
            jobs,
            feedback: feedback.clone(),
        };
        let ready = ready.clone();
        clients.push(Client {
            start,
            drafts,
            feedback,
            thread: thread::spawn(move || connection(seat, ready)),
        });
    }
    let mut initial: Vec<Option<(Vec<OpId>, u32)>> = vec![None; hot.len()];
    for _ in 0..clients.len() {
        let (index, watched) = readied.recv().context("a connection's thread ended")?;
        for (h, heads, len) in watched.with_context(|| format!("client {index}"))? {
            initial[h] = Some((heads, len));
        }
    }
    let initial = initial
        .into_iter()
        .map(|view| view.context("a hot document that nobody watches"))
        .collect::<Result<_>>()?;
    Ok((clients, initial))
}

/// Fails unless the process that listens on the host's socket is `pid`, whose
/// memory the run samples.
fn listens(target: &Target, pid: u32) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let peer = runtime.block_on(client::connect(target))?.peer;
    ensure!(
        peer.and_then(|p| u32::try_from(p).ok()) == Some(pid),
        "the socket's listener is {peer:?}, the sampled process is {pid}"
    );
    Ok(())
}

/// The host's memory over a run, as sampled.
#[derive(Default)]
pub(super) struct Peak {
    resident: u64,
    high_water: Option<u64>,
    samples: u64,
    /// Linux keeps a `VmHWM`, so there a reading without one fails the run.
    needs_high_water: bool,
    /// Set by one such reading and never cleared.
    missed: bool,
}

impl Peak {
    pub(super) fn new(needs_high_water: bool) -> Self {
        Self {
            needs_high_water,
            ..Self::default()
        }
    }

    /// Every reading of the host up to the boundary comes here, one that gets
    /// no pair with the unlock's too, so that its high water is in the maximum.
    pub(super) fn note(&mut self, reading: Option<Memory>) {
        let high_water = reading.and_then(|m| m.high_water);
        self.missed |= self.needs_high_water && high_water.is_none_or(|h| h == 0);
        if let Some(memory) = reading {
            self.resident = self.resident.max(memory.resident);
            self.high_water = self.high_water.max(high_water);
        }
    }

    /// A reading that counts as a sample.
    pub(super) fn record(&mut self, memory: Memory) {
        self.note(Some(memory));
        self.samples += 1;
    }

    fn sample(&mut self, host: &Host) -> Option<Memory> {
        let reading = host.memory();
        match reading {
            Some(memory) => self.record(memory),
            None => self.note(None),
        }
        reading
    }

    pub(super) fn samples(&self) -> u64 {
        self.samples
    }

    #[cfg(test)]
    pub(super) fn resident(&self) -> u64 {
        self.resident
    }

    /// The load's last sample, shared with stress so that neither side can
    /// miss a peak at the boundary. Gives it and the figure that the line
    /// judges: the highest `VmHWM` read up to here (D104). `/proc`'s counters
    /// are approximate, so no comparison of one with another refuses anything,
    /// only a reading that is missing or zero.
    fn finish(&mut self, last: Option<Memory>) -> Result<(Memory, u64)> {
        let last = last.context("no host memory at the end of the load")?;
        // Into the figures first, so that a run that fails keeps them.
        self.record(last);
        ensure!(last.resident > 0, "no final resident reading");
        ensure!(!self.missed, "a host reading came without VmHWM (D104)");
        // A native smoke can supply a line on a system that offers only
        // sampled RSS.
        Ok((last, self.high_water.unwrap_or(self.resident)))
    }

    /// [`Self::finish`] after `reads`: the end check is part of the load, so
    /// the last sample comes after it.
    fn close<T>(
        &mut self,
        reads: impl FnOnce() -> T,
        sample: impl FnOnce() -> Option<Memory>,
    ) -> (T, Result<(Memory, u64)>) {
        let seen = reads();
        (seen, self.finish(sample()))
    }
}

struct Driven {
    clock: crate::spike2::shared::Clock,
    generators: Vec<GenReport>,
    ended: Vec<Ended>,
    seats: Vec<SeatAtRest>,
    viewed: Vec<Viewed>,
    unpublished: usize,
    /// The cold opens handed to the connections.
    cold_opens: u64,
    imports: Vec<Imported>,
    failure: Option<String>,
}

/// What the load of one run works on.
struct Stage<'a> {
    plan: &'a Plan,
    meta: &'a SetupMeta,
    repo: RepoId,
    hot: Vec<DocId>,
    cold: Vec<DocId>,
    /// The frames of the imports.
    frames: PathBuf,
}

/// Starts the generators, and waits until every command is answered and every
/// commit published.
fn drive(
    stage: &Stage<'_>,
    clients: Vec<Client>,
    sh: Arc<Shared>,
    host: &mut Host,
    peak: &mut Peak,
) -> Result<Driven> {
    let Stage {
        plan,
        meta,
        repo,
        ref hot,
        ref cold,
        ref frames,
    } = *stage;
    let seed = meta.params.seed;
    let board = Arc::new(Board::default());
    let done = Arc::new(AtomicBool::new(false));
    let run = Run {
        shared: sh.clone(),
        board: board.clone(),
        hot: Arc::new(hot.clone()),
        repo,
        seed,
        done: done.clone(),
        tip: client::Tip::default(),
        // The first agent: only people watch.
        tip_reader: plan.people as u16,
    };
    for c in &clients {
        c.start.send(run.clone()).context("a connection ended")?;
    }
    let ctx = Ctx {
        shared: sh.clone(),
        repo: Repo::from_seed(seed),
        hot: hot.clone(),
        seed,
        undo_p: plan.params.undo_p,
        redo_p: plan.params.redo_p,
        burst_keys: plan.params.burst_keys,
        long_branch_every: Duration::from_secs_f64(plan.params.long_branch_every_s),
    };
    // Clones for what runs beside the typing, on the agents' connections.
    let agents: Vec<_> = clients[plan.people..]
        .iter()
        .map(|c| c.drafts.clone())
        .collect();
    let carrier = agents.last().context("no agent")?.clone();
    let reader = (!cold.is_empty()).then(|| {
        let (sh, cold) = (sh.clone(), cold.clone());
        let interval = Duration::from_millis(plan.params.cold_open_ms);
        thread::spawn(move || background::cold_reader(&sh, &agents, &cold, interval, seed))
    });
    let importer = (!meta.imports.is_empty()).then(|| {
        let (sh, frames) = (sh.clone(), frames.clone());
        let sections: Vec<ImportSection> = meta.imports.clone();
        let at: Vec<Duration> = plan
            .params
            .import_at_s
            .iter()
            .map(|&s| Duration::from_secs_f64(s))
            .collect();
        thread::spawn(move || background::importer(sh, carrier, &frames, &sections, &at))
    });
    let mut generators = Vec::new();
    let mut connections = Vec::new();
    for (index, c) in clients.into_iter().enumerate() {
        let (ctx, writer) = (ctx.clone(), process::host_writer(meta)?);
        let drafts = Drafts {
            tx: c.drafts,
            feedback: c.feedback,
        };
        let (people, agents) = (plan.people, plan.agents);
        generators.push(thread::spawn(move || {
            let client = index as u16;
            if index < people {
                load::person_to(ctx, index, client, writer, drafts)
            } else {
                load::agent_to(ctx, index - people, agents, client, writer, drafts)
            }
        }));
        connections.push(c.thread);
    }

    eprintln!("load: generators started");
    let deadline = sh.clock.end + plan.settle;
    let mut reports: Vec<Option<GenReport>> = generators.iter().map(|_| None).collect();
    let mut generators: Vec<_> = generators.into_iter().map(Some).collect();
    loop {
        peak.sample(host);
        if let Err(e) = host.running() {
            sh.fail(format!("{e:#}"));
        }
        for (slot, report) in generators.iter_mut().zip(&mut reports) {
            if let Some(handle) = slot.take_if(|h| h.is_finished()) {
                match handle.join() {
                    Ok(r) => *report = Some(r),
                    Err(_) => sh.fail("a generator panicked".into()),
                }
            }
        }
        let settled = reports.iter().enumerate().all(|(i, r)| {
            r.as_ref()
                .is_some_and(|r| r.sent == sh.resolved[i].load(Ordering::SeqCst))
        });
        let beside = reader.as_ref().is_none_or(|h| h.is_finished())
            && importer.as_ref().is_none_or(|h| h.is_finished());
        let owed = !(settled && beside);
        if !owed {
            // A connection ends now, unless a call of its own is never
            // answered: an open, or the last acknowledgement.
            done.store(true, Ordering::SeqCst);
        }
        if sh.is_failed() || (!owed && connections.iter().all(|c| c.is_finished())) {
            break;
        }
        if Instant::now() > deadline {
            let what = if !settled {
                "commands not answered and published"
            } else if !beside {
                "imports not done"
            } else {
                "connections not ended, or watchers not at the streams' tip,"
            };
            let secs = plan.settle.as_secs();
            sh.fail(format!("{what} within {secs} s of the window"));
        }
        thread::sleep(SAMPLE);
    }
    // Before `done`: they hold senders the connections wait on.
    let cold_opens = match reader.map(thread::JoinHandle::join) {
        Some(Ok(handed)) => handed,
        Some(Err(_)) => {
            sh.fail("the cold reader panicked".into());
            0
        }
        None => 0,
    };
    let imports = match importer.map(thread::JoinHandle::join) {
        Some(Ok(Ok(imports))) => imports,
        Some(Ok(Err(e))) => {
            sh.fail(format!("the importer: {e:#}"));
            Vec::new()
        }
        Some(Err(_)) => {
            sh.fail("the importer panicked".into());
            Vec::new()
        }
        None => Vec::new(),
    };
    done.store(true, Ordering::SeqCst);
    for handle in generators.into_iter().flatten() {
        // A failed run: its generators stop at their next look.
        if let Ok(report) = handle.join() {
            let index = usize::from(report.client);
            reports[index] = Some(report);
        }
    }
    let mut ended = Vec::new();
    let mut seats = Vec::new();
    for handle in connections {
        match handle.join() {
            Ok(Ok((end, seat))) => {
                ended.push(end);
                seats.push(seat);
            }
            Ok(Err(e)) => sh.fail(format!("{e:#}")),
            Err(_) => sh.fail("a connection panicked".into()),
        }
    }
    peak.sample(host);
    let (viewed, unpublished) = board.take();
    let failure = sh.failure.lock().expect("failure").clone();
    Ok(Driven {
        clock: sh.clock,
        generators: reports.into_iter().flatten().collect(),
        ended,
        seats,
        viewed,
        unpublished,
        cold_opens,
        imports,
        failure,
    })
}

/// Reads every watched document again, on a connection of its own, and gives
/// those the watcher does not hold as the host does.
async fn verify(
    target: &Target,
    hot: &[DocId],
    watched: &[&Watched],
    imports: &[(String, DocId, &str)],
) -> Result<(Vec<usize>, Vec<String>)> {
    let mut host = client::connect(target).await?;
    let window = host.limits.window_min_bytes;
    let mut differ = Vec::new();
    for held in watched {
        let mut fresh = HashMap::new();
        let subscription = client::open(
            &mut host.client,
            &mut fresh,
            held.hot,
            hot[held.hot],
            window,
        )
        .await?;
        let now = &fresh[&subscription];
        let (mut a, mut b) = (now.heads.clone(), held.heads.clone());
        a.sort();
        b.sort();
        if now.text != held.text || a != b {
            differ.push(held.hot);
        }
        let close = Call::StreamClose(StreamClose { subscription });
        host.client.call(&close).await?;
    }
    let mut imports_differ = Vec::new();
    for (name, doc, text) in imports {
        let mut fresh = HashMap::new();
        let subscription =
            client::open(&mut host.client, &mut fresh, usize::MAX, *doc, window).await?;
        if fresh[&subscription].text != *text {
            imports_differ.push(name.clone());
        }
        let close = Call::StreamClose(StreamClose { subscription });
        host.client.call(&close).await?;
    }
    Ok((differ, imports_differ))
}

fn summary(samples: impl Iterator<Item = (&'static str, u64)>) -> Value {
    let mut by_class: BTreeMap<&str, Vec<u64>> = BTreeMap::new();
    for (class, ns) in samples {
        by_class.entry(class).or_default().push(ns);
    }
    let classes = by_class
        .into_iter()
        .map(|(class, ns)| (class.to_string(), json!(percentiles(&ns))))
        .collect::<serde_json::Map<_, _>>();
    Value::Object(classes)
}

fn cold_opens(driven: &Driven) -> impl Iterator<Item = &background::Opened> {
    driven.ended.iter().flat_map(|e| &e.tally.cold)
}

fn during_an_import(imports: &[Imported], at: Instant) -> bool {
    imports
        .iter()
        .any(|i| i.start <= at && i.completed.is_none_or(|end| at <= end))
}

fn imported(driven: &Driven) -> Value {
    let at = |t: Instant| driven.clock.rel_ns(t);
    driven
        .imports
        .iter()
        .map(|i| {
            json!({
                "name": i.name,
                "frames": i.frames,
                "admitted": i.admitted,
                "entries": i.entries,
                "bytes": i.bytes,
                "scheduled_ns": at(i.scheduled),
                "start_ns": at(i.start),
                "completed_ns": i.completed.map(at),
                "longest_entry_ns": i.longest_entry_ns,
            })
        })
        .collect()
}

/// Partition the same measured keystrokes as the main summaries.
/// Membership uses the scheduled time, including both endpoints, as
/// for viewer_during_import. Delayed sends never move between groups.
fn import_windows<'a>(
    imports: &[Imported],
    answered: impl Iterator<Item = &'a Answered>,
    viewed: impl Iterator<Item = &'a Viewed>,
) -> Value {
    use crate::spike2::shared::Class;

    // Only after the clock stops. Keep the threshold separate from the
    // quantiles so the contribution to a miss can be counted exactly.
    #[derive(Default)]
    struct Samples {
        answer: Vec<u64>,
        sent: Vec<u64>,
        wait: Vec<u64>,
        viewer: Vec<u64>,
    }
    let mut groups = [Samples::default(), Samples::default()];
    let group = |t| usize::from(during_an_import(imports, t));
    for a in answered.filter(|a| a.committed && a.class == Class::Keystroke) {
        let g = &mut groups[group(a.scheduled)];
        g.answer.push(a.from_scheduled_ns);
        g.sent.push(a.from_sent_ns);
        g.wait.push(a.wait_ns);
    }
    for v in viewed.filter(|v| v.class == Class::Keystroke) {
        groups[group(v.scheduled)].viewer.push(v.from_scheduled_ns);
    }
    let record = |values: &[u64]| {
        json!({
            "ns": percentiles(values),
            "over_16ms": values.iter().filter(|n| **n > 16_000_000).count(),
        })
    };
    let [outside, during] = groups.map(|s| {
        json!({
            "answer": record(&s.answer),
            "answer_from_send": record(&s.sent),
            "wait_before_send": record(&s.wait),
            "viewer": record(&s.viewer),
        })
    });
    json!({"outside":outside, "during":during})
}

/// Latencies of the commands scheduled inside the measured window.
fn latency(driven: &Driven) -> (Value, usize, Value) {
    let inside = |at: Instant| driven.clock.in_window(at);
    let answered = || {
        driven
            .ended
            .iter()
            .flat_map(|e| &e.tally.answered)
            .filter(|a| inside(a.scheduled))
    };
    let viewed = || driven.viewed.iter().filter(|v| inside(v.scheduled));
    let mut value = answers(&answered().collect::<Vec<_>>());
    let rest = json!({
        "wait_before_send": summary(answered().map(|a| (class_name(a.class), a.wait_ns))),
        "viewer": summary(viewed().map(|v| (class_name(v.class), v.from_scheduled_ns))),
        "viewer_from_send": summary(viewed().map(|v| (class_name(v.class), v.from_sent_ns))),
        "viewer_samples_behind_a_call": viewed().filter(|v| v.behind_call).count(),
        "viewer_during_import": summary(
            viewed()
                .filter(|v| during_an_import(&driven.imports, v.scheduled))
                .map(|v| (class_name(v.class), v.from_scheduled_ns)),
        ),
        "cold_open": summary(
            cold_opens(driven)
                .filter(|o| inside(o.scheduled))
                .map(|o| ("cold_open", o.from_scheduled_ns)),
        ),
        "cold_open_from_send": summary(
            cold_opens(driven)
                .filter(|o| inside(o.scheduled))
                .map(|o| ("cold_open", o.from_sent_ns)),
        ),
    });
    if let (Value::Object(value), Value::Object(rest)) = (&mut value, rest) {
        value.extend(rest);
    }
    let windows = import_windows(&driven.imports, answered(), viewed());
    (value, answered().filter(|a| a.committed).count(), windows)
}

/// The answers' latencies. `answer` and `answer_from_send`, which the rows
/// judge, are of the commands that committed. A refusal commits nothing and is
/// quick, so it would improve them: it is recorded apart.
fn answers(answered: &[&Answered]) -> Value {
    let of = |committed: bool, ns: fn(&Answered) -> u64| {
        let them = answered.iter().filter(|a| a.committed == committed);
        summary(them.map(|a| (class_name(a.class), ns(a))))
    };
    json!({
        "answer": of(true, |a| a.from_scheduled_ns),
        "answer_from_send": of(true, |a| a.from_sent_ns),
        "answer_refused": of(false, |a| a.from_scheduled_ns),
        "answer_refused_from_send": of(false, |a| a.from_sent_ns),
    })
}

/// The latency the row judges, `answer`, with the viewer's beside it: answers
/// can be quick while the viewers are far behind.
fn judged(latencies: &Value) -> Value {
    let p99 = |of: &str| {
        let classes = latencies[of].as_object().into_iter().flatten();
        let each = classes.map(|(class, it)| (class.clone(), it["p99_ns"].clone()));
        Value::Object(each.collect())
    };
    json!({
        "row": "ipc_host_tail_latency",
        "latency": "answer",
        "p99_ns": p99("answer"),
        "viewer_beside_it_p99_ns": p99("viewer"),
    })
}

/// Each watching connection's backlog at `done`, and how long clearing it took.
fn catch_up(driven: &Driven) -> Value {
    let each = driven.ended.iter().filter_map(|e| {
        let c = e.tally.catch_up?;
        Some(json!({
            "client": e.index,
            "watched": c.watched,
            "behind_at_done": c.behind_at_done,
            "pushes": c.pushes,
            "ns": c.ns,
        }))
    });
    each.collect()
}

fn counts(driven: &Driven) -> Value {
    let tallies = || driven.ended.iter().map(|e| &e.tally);
    let mut conflicts: BTreeMap<&str, u64> = BTreeMap::new();
    for t in tallies() {
        for (reason, n) in &t.conflicts {
            *conflicts.entry(reason).or_default() += n;
        }
    }
    let total = |of: fn(&Tally) -> u64| tallies().map(of).sum::<u64>();
    let generated = |of: fn(&GenReport) -> u64| driven.generators.iter().map(of).sum::<u64>();
    json!({
        "sent": generated(|g| g.sent),
        "committed": total(|t| t.committed),
        "conflicts": conflicts,
        "empty_undo": total(|t| t.empty_undo),
        "redo_without_target": total(|t| t.redo_without_target),
        "rebased": total(|t| t.rebased),
        "corrected": total(|t| t.corrected),
        "stale": total(|t| t.stale),
        "multi_head": total(|t| t.multi_head),
        "keystrokes": generated(|g| g.keystrokes),
        "undos": generated(|g| g.undos),
        "redos": generated(|g| g.redos),
        "agent_blocks": generated(|g| g.blocks),
        "agent_edits": generated(|g| g.edits),
        "long_branches": generated(|g| g.long_branch),
        "cold_opens": cold_opens(driven).count(),
    })
}

fn identity(
    corpus: &Path,
    plan: &Plan,
    setup: &Setup,
    store_db: &str,
    host_binary: &Path,
) -> Result<Value> {
    let seed = setup.meta.params.seed;
    let scale = plan.scale(artifact::planned_corpus(setup));
    let mut head = artifact::header("load", scale, corpus, seed, store_db, host_binary)?;
    head["workload"] = json!({
        "people": plan.people,
        "agents": plan.agents,
        "warmup_secs": plan.params.warmup_secs,
        "minutes": plan.params.minutes,
        "hot_docs": setup.meta.hot.len(),
        "cold_docs": setup.cold.len(),
        "settle_secs": plan.settle.as_secs(),
        "undo_p": plan.params.undo_p,
        "redo_p": plan.params.redo_p,
        "burst_keys": [plan.params.burst_keys.0, plan.params.burst_keys.1],
        "long_branch_every_s": plan.params.long_branch_every_s,
        "edits": "doc.edit, undo.intent and redo.ops, one in flight a connection, one author",
        "imports": {
            "traces": setup.meta.imports.iter().map(|s| &s.name).collect::<Vec<_>>(),
            "at_s": plan.params.import_at_s,
            "as": "entry.submit, one in flight, on the last agent's connection",
            "entry_frames": ENTRY_FRAMES,
            "entry_bytes": ENTRY_BYTES,
        },
        "cold_opens": {
            "every_ms": plan.params.cold_open_ms,
            "as": "stream.open, its snapshot installed, stream.close",
            "on": "the agents' connections in turn",
            "client_cache": "none",
        },
    });
    Ok(head)
}

pub(super) fn run(args: &Args, corpus: &Path, work: &Path, out: &Path) -> Result<()> {
    let mut plan = Plan::from(args)?;
    let joint = Joint::options(args, work, out)?;
    ensure!(
        plan.smoke || !out.exists(),
        "{} exists: move it away to measure again",
        out.display()
    );
    let attach = args
        .get("attach")
        .map(|pid| pid.parse::<u32>().context("--attach is not a process id"))
        .transpose()?;
    if attach.is_none() {
        process::prepare(corpus, work)?;
    }
    let setup = process::setup(corpus)?;
    ensure!(
        setup.cold.len() >= plan.people + plan.agents,
        "too few cold documents for the last step"
    );
    let store_db = setup.audit_db_sha256()?;
    let window = plan.params.minutes * 60.0;
    plan.params.import_at_s = default_import_at(window, setup.meta.imports.len());
    let frames = corpus.join("imports.frames");
    let frames_sha256 = sha256_file(&frames)?;
    ensure!(
        frames_sha256 == setup.meta.frames_sha256,
        "{} is not the file setup wrote",
        frames.display()
    );
    let binary = match attach {
        Some(pid) => PathBuf::from(format!("/proc/{pid}/exe")),
        None => args.get("host").context("missing --host")?.into(),
    };
    let mut artifact = identity(corpus, &plan, &setup, &store_db, &binary)?;
    artifact["inputs_sha256"]["import_frames"] = json!(frames_sha256);
    if let Some(joint) = &joint {
        joint.seal(&mut artifact)?;
    }
    let layout = Layout::at(work);
    let seed = setup.meta.params.seed;
    let repo = Repo::from_seed(seed).id;
    let hot = setup
        .meta
        .hot
        .iter()
        .map(|h| parse_hex32(&h.doc).map(NodeId))
        .collect::<Result<Vec<_>>>()?;
    let mut host = match attach {
        Some(pid) => Host::Attached(pid),
        None => Host::spawn(&binary, None, &layout, repo, &work.join("host.log"))?,
    };
    let socket = layout.await_socket(&mut host)?;
    let target = Target {
        socket,
        repo,
        instance: layout.instance()?,
        author: process::host_writer(&setup.meta)?.author,
    };
    // With `--attach`, nothing else ties the sampled process to the socket.
    listens(&target, host.pid())?;
    let mut peak = Peak::new(cfg!(target_os = "linux"));
    let (clients, initial) = open_clients(&plan, &target, &hot)?;
    let at_start = peak.sample(&host);
    let sh = worker::start(&plan.params, initial, plan.people + plan.agents);
    let stage = Stage {
        plan: &plan,
        meta: &setup.meta,
        repo,
        hot,
        cold: setup.cold.iter().map(|&id| NodeId(id)).collect(),
        frames,
    };
    let mut driven = drive(&stage, clients, sh, &mut host, &mut peak)?;
    let connections = plan.people + plan.agents;
    let mut unlock_readings = 0_u64;
    let companion = joint.map(|joint| {
        let measured = (|| -> Result<Value> {
            ensure!(driven.failure.is_none(), "not run: the load failed");
            let before = still_connected(&mut driven.seats, &target, connections)?;
            let sampled = peak.samples();
            let mut record = joint.measure(&artifact, &mut host, &mut peak)?;
            unlock_readings = peak.samples() - sampled;
            let after = still_connected(&mut driven.seats, &target, connections)?;
            record["connections_before_unlock"] = json!(before);
            record["connections_after_unlock"] = json!(after);
            Ok(record)
        })();
        peak.sample(&host);
        (joint, measured)
    });
    // Verification opens its own connection, even at the admission limit.
    driven.seats.clear();
    let hot = stage.hot;
    let stage_docs = stage.cold;
    let watched: Vec<&Watched> = driven
        .ended
        .iter()
        .flat_map(|e| e.watched.values())
        .collect();
    // Nothing from here on loses the run: what goes wrong is a field.
    let check = || -> Result<(Vec<usize>, Vec<String>)> {
        let imports = setup
            .meta
            .imports
            .iter()
            .map(|section| {
                let text = setup.oracles.iter().find(|(name, _)| *name == section.name);
                let (_, text) = text.context("an import without its oracle")?;
                let doc = NodeId(parse_hex32(&section.doc)?);
                Ok((section.name.clone(), doc, text.as_str()))
            })
            .collect::<Result<Vec<_>>>()?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        runtime.block_on(bounded(verify(&target, &hot, &watched, &imports)))
    };
    let reads = || match &driven.failure {
        Some(_) => (None, None, None),
        None => match check() {
            Ok((differ, imports)) => (Some(differ), Some(imports), None),
            Err(e) => (None, None, Some(format!("{e:#}"))),
        },
    };
    let ((differ, imports_differ, check_error), boundary) = peak.close(reads, || host.memory());
    let host_cgroup = || attach.map(|pid| cgroup(&format!("/proc/{pid}/root")));
    let before_stress = host_cgroup();

    let findings: Vec<&String> = driven
        .ended
        .iter()
        .flat_map(|e| &e.tally.findings)
        .collect();
    let incomplete: Vec<String> = driven
        .generators
        .iter()
        .filter_map(|g| {
            let why = g.incomplete.clone();
            why.or_else(|| {
                (g.snapshot_gaps + g.cover_timeouts > 0).then(|| format!("{}: gaps", g.label))
            })
        })
        .collect();
    let load_ok = driven.failure.is_none()
        && findings.is_empty()
        && incomplete.is_empty()
        && driven.unpublished == 0
        && differ.as_ref().is_some_and(Vec::is_empty)
        && imports_differ.as_ref().is_some_and(Vec::is_empty)
        && check_error.is_none()
        && driven.imports.len() == setup.meta.imports.len()
        && driven.imports.iter().all(|i| i.admitted == i.frames)
        && cold_opens(&driven).count() as u64 == driven.cold_opens;
    let (latencies, samples, windows) = latency(&driven);
    let judged_peak = boundary.as_ref().ok().map(|&(_, bytes)| bytes);
    let verdict = peak_line_verdict(plan.peak_line, judged_peak);
    if verdict == "missed" {
        eprintln!(
            "PEAK LINE MISSED: the host held {:?} bytes, the line is {:?}",
            judged_peak, plan.peak_line
        );
    }
    // Why the run does not count, though its figures stand in the artifact.
    let mut void: Vec<String> = driven.failure.iter().cloned().collect();
    if !load_ok && void.is_empty() {
        void.push("the load: see findings, incomplete, imports and the end check".into());
    }
    let mut unfinished = void.clone();
    unfinished.push("the last step did not finish".into());
    let mut fields = json!({
        "latency_judged": judged(&latencies),
        "latency": latencies,
        "keystrokes_by_import": windows,
        "catch_up": catch_up(&driven),
        "samples": samples,
        "counts": counts(&driven),
        "container_config": {
            "memory_limit": plan.memory_limit,
            "peak_line": plan.peak_line,
            "attached": attach.is_some(),
            "driver_cgroup": cgroup(""),
            // A host the driver started shares the driver's. The first is read
            // before the last step, whose memory the peak would else hold.
            "host_cgroup": before_stress,
            "host_cgroup_after_stress": null,
        },
        "memory": {
            "host_resident_before_load": at_start.map(|m| m.resident),
            "host_high_water_before_load": at_start.and_then(|m| m.high_water),
            "host_resident_peak": peak.resident,
            "host_high_water": peak.high_water,
            "readings": peak.samples,
            "of_which_during_unlock": unlock_readings,
            "period_ms": SAMPLE.as_millis() as u64,
        },
        "findings": findings,
        "incomplete": incomplete,
        "failure": driven.failure,
        "unpublished": driven.unpublished,
        "watched": watched.len(),
        "watched_differing": differ,
        "imports": imported(&driven),
        "imports_differing": imports_differ,
        "check_error": check_error,
        // The last step, apart from the load's peak and its line.
        "stress": null,
        "stress_error": "did not finish",
        "stop_error": null,
        // Apart from the exit code, which says only that the load ran as it
        // should: a run can end well and miss its line.
        "peak_line_verdict": verdict,
        // Until the last step has ended.
        "exit_code": 1,
        "void_because": unfinished,
    });
    // Before the last step, which can take the host with it, and in a
    // container the driver with the host.
    artifact::write(out, artifact.clone(), fields.clone())?;
    let mut stress_ok = false;
    let stressed = match (&driven.failure, boundary) {
        (Some(_), _) => Err(anyhow!("not run: the load failed")),
        (None, Err(error)) => Err(error),
        (None, Ok((before, _))) => {
            let docs = &stage_docs[stage_docs.len() - connections..];
            stress::run(&target, &mut host, docs, seed, before)
        }
    };
    match stressed {
        Ok((record, ok)) => {
            stress_ok = ok;
            fields["stress"] = record;
            fields["stress_error"] = Value::Null;
        }
        Err(e) => fields["stress_error"] = json!(format!("{e:#}")),
    }
    fields["container_config"]["host_cgroup_after_stress"] = json!(host_cgroup());
    let stopped = host.stop();
    if let Err(e) = &stopped {
        fields["stop_error"] = json!(format!("{e:#}"));
    }
    let mut ok = load_ok && stress_ok && stopped.is_ok();
    if let Some((_, Err(error))) = &companion {
        ok = false;
        void.push(format!("joint unlock: {error:#}"));
    }
    if !stress_ok {
        void.push("the last step failed or was refused: see stress, stress_error".into());
    }
    if stopped.is_err() {
        void.push("the host did not stop: see stop_error".into());
    }
    fields["void_because"] = json!(void);
    fields["exit_code"] = json!(u8::from(!ok));
    artifact::write(out, artifact.clone(), fields)?;
    if let Some((joint, measured)) = companion {
        joint.finish(artifact, out, ok, measured)?;
    }
    ensure!(ok, "the load failed: see {}", out.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Answered, answers, peak_line_verdict};
    use crate::spike2::shared::Class;

    #[test]
    fn the_scheduled_keystroke_belongs_to_exactly_one_import_group() {
        use super::{Imported, Viewed, import_windows};
        use std::time::{Duration, Instant};
        let t = Instant::now();
        let at = |n| t + Duration::from_millis(n);
        let import = |start, end: Option<u64>| Imported {
            name: "test".into(),
            frames: 1,
            admitted: 1,
            entries: 1,
            bytes: 1,
            scheduled: t,
            start: at(start),
            completed: end.map(at),
            longest_entry_ns: 0,
        };
        let windows = [import(5, Some(7)), import(7, Some(9)), import(20, None)];
        let sample = |n, ms: u64, class, committed| Answered {
            class,
            scheduled: at(n),
            from_scheduled_ns: ms * 1_000_000u64,
            from_sent_ns: 1_000_000,
            wait_ns: (ms - 1) * 1_000_000u64,
            committed,
        };
        let keys = [
            sample(4, 17, Class::Keystroke, true),
            sample(5, 16, Class::Keystroke, true),
            sample(7, 19, Class::Keystroke, true),
            sample(9, 3, Class::Keystroke, true),
            sample(10, 15, Class::Keystroke, true),
            sample(11, 5, Class::Keystroke, false),
            sample(21, 22, Class::Keystroke, true),
            sample(22, 99, Class::Undo, true),
        ];
        let views = keys
            .iter()
            .filter(|k| k.committed)
            .map(|k| Viewed {
                class: k.class,
                scheduled: k.scheduled,
                from_scheduled_ns: k.from_scheduled_ns + 1,
                from_sent_ns: k.from_sent_ns + 1,
                behind_call: false,
            })
            .collect::<Vec<_>>();
        let groups = import_windows(&windows, keys.iter(), views.iter());
        for (name, n, ms, over) in [("during", 4, 60, 2), ("outside", 2, 32, 1)] {
            let g = &groups[name];
            assert_eq!(g["answer"]["ns"]["count"], n);
            assert_eq!(g["answer"]["ns"]["sum_ns"], ms * 1_000_000);
            assert_eq!(g["answer"]["over_16ms"], over);
            assert_eq!(g["answer_from_send"]["over_16ms"], 0);
            assert_eq!(g["wait_before_send"]["ns"]["sum_ns"], (ms - n) * 1_000_000);
            assert_eq!(g["viewer"]["ns"]["sum_ns"], ms * 1_000_000 + n);
        }
        let none = import_windows(&[], keys.iter(), views.iter());
        assert!(none["during"]["answer"]["ns"].is_null());
        assert_eq!(none["outside"]["answer"]["ns"]["count"], 6);
    }

    #[test]
    fn a_fast_refusal_does_not_improve_the_judged_answers() {
        let answered = |ms: u64, committed: bool| Answered {
            class: Class::Keystroke,
            scheduled: std::time::Instant::now(),
            from_scheduled_ns: ms * 1_000_000,
            from_sent_ns: ms * 1_000_000,
            wait_ns: 0,
            committed,
        };
        let all = [answered(100, true), answered(1, false), answered(1, false)];
        let value = answers(&all.iter().collect::<Vec<_>>());
        for key in ["answer", "answer_from_send"] {
            assert_eq!(value[key]["keystroke"]["count"], 1, "{key}");
            assert_eq!(value[key]["keystroke"]["p50_ns"], 100_000_000, "{key}");
        }
        assert_eq!(value["answer_refused"]["keystroke"]["count"], 2);
        assert_eq!(value["answer_refused"]["keystroke"]["p99_ns"], 1_000_000);
    }

    #[test]
    fn include_the_end_check_before_stress() {
        use super::{Memory, Peak};
        let mut peak = Peak::new(true);
        // An earlier RSS above every high water, as counters kept per CPU can
        // read.
        peak.record(Memory {
            resident: 12,
            high_water: Some(10),
        });
        assert!(peak.finish(None).is_err());
        // A last reading that is refused still leaves its high water.
        let mut refused = Peak::new(true);
        let empty = Memory {
            resident: 0,
            high_water: Some(12),
        };
        assert!(refused.finish(Some(empty)).is_err());
        assert_eq!(refused.high_water, Some(12));
        // The sample is there only once the reads have run.
        let read = std::cell::Cell::new(false);
        let last = Memory {
            resident: 8,
            high_water: Some(11),
        };
        let ((), boundary) = peak.close(|| read.set(true), || read.get().then_some(last));
        let (before, judged) = boundary.unwrap();
        assert_eq!(before.high_water, Some(11));
        // Judged is the highest VmHWM, not the higher RSS.
        assert_eq!(judged, 11);
        assert_eq!(
            (peak.resident, peak.high_water, peak.samples),
            (12, Some(11), 2)
        );
        assert_eq!(peak_line_verdict(Some(10), Some(judged)), "missed");
        // A later reading below an earlier one refuses and lowers nothing.
        let fallen = Memory {
            resident: 8,
            high_water: Some(9),
        };
        let (before, judged) = peak.finish(Some(fallen)).unwrap();
        assert_eq!((before.high_water, judged), (Some(9), 11));
    }

    #[test]
    fn every_host_reading_counts_and_one_without_vmhwm_fails_the_run() {
        use super::{Memory, Peak};
        let at = |high_water| Memory {
            resident: 8,
            high_water,
        };
        // A reading that is no sample, which no later one reaches, is judged.
        let mut peak = Peak::new(true);
        peak.note(Some(at(Some(12))));
        assert_eq!(peak.samples(), 0);
        assert_eq!(peak.finish(Some(at(Some(11)))).unwrap().1, 12);

        for bad in [None, Some(at(None)), Some(at(Some(0)))] {
            let mut peak = Peak::new(true);
            peak.note(bad);
            assert!(peak.finish(Some(at(Some(11)))).is_err(), "kept");
            assert!(Peak::new(true).finish(bad).is_err(), "as the last");
            // A system without the mark is judged by what it has.
            let mut peak = Peak::new(false);
            peak.note(bad);
            assert_eq!(peak.finish(Some(at(Some(11)))).unwrap().1, 11);
        }
    }

    #[test]
    fn the_peak_line_is_passed_missed_or_not_judged() {
        assert_eq!(peak_line_verdict(Some(10), Some(10)), "passed");
        assert_eq!(peak_line_verdict(Some(10), Some(11)), "missed");
        assert_eq!(peak_line_verdict(Some(10), None), "not judged");
        assert_eq!(peak_line_verdict(None, Some(11)), "not judged");
    }
}
