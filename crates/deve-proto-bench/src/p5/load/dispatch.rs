//! Bounded channels and queues. Every producer closes its queue on exit.
use super::{
    Host, Recorder,
    offer::{Pending, Sender},
};
use crate::{
    p2d::ns,
    spike2::{
        corpus::SetupMeta,
        harness::RunParams,
        load::{self, BulkMsg, Ctx, GenReport, StreamRec},
        production::{
            clock,
            writer::{Work, next_work},
        },
        shared::{Class, Item, Level, OpMeta, Queues, Shared},
        worker::{self, ColdRec, ColdSource},
        writer::{BULK_BYTES, BULK_SLICE, MAX_OPS, WriterGuard},
    },
};
use anyhow::{Context, Result, bail, ensure};
use deve_core::{Point, with_point_observer};
use deve_ledger::{Response, State, store::DeliverySliceLimits};
use deve_model::DocId;
use serde_json::{Value, json};
use std::{
    cell::Cell,
    collections::VecDeque,
    path::Path,
    rc::Rc,
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

type Queue = Queues<Pending>;

struct Close<'a>(&'a Queue, bool);
impl Drop for Close<'_> {
    fn drop(&mut self) {
        self.0.close(self.1);
    }
}

/// A thread that panics stops the run.
struct Watch<'a>(&'a Shared, &'static str);
impl Drop for Watch<'_> {
    fn drop(&mut self) {
        if thread::panicking() {
            self.0.fail(format!("{}: panicked", self.1));
        }
    }
}

/// A thread's own result. A panic is already the run's failure, recorded by
/// its [`Watch`]; joining it here keeps `thread::scope` from unwinding.
fn joined<T>(t: thread::ScopedJoinHandle<'_, T>) -> Option<T> {
    t.join().ok()
}

/// Runs a thread's work and stops the run if it fails.
fn watch<T>(sh: &Shared, name: &'static str, work: impl FnOnce() -> Result<T>) -> Result<T> {
    let _panic = Watch(sh, name);
    let result = work();
    if let Err(e) = &result {
        sh.fail(format!("{name}: {e:#}"));
    }
    result
}

/// Interactive channel, interactive queue, bulk channel, bulk queue. A
/// channel's level counts a send blocked on it.
type Depths = [u64; 4];
fn depths(q: &Queue, sh: &Shared) -> Depths {
    let (interactive, bulk) = q.with(|q| (q.interactive.len(), q.bulk.len()));
    [
        sh.interactive_chan.now(),
        interactive as u64,
        sh.bulk_chan.now(),
        bulk as u64,
    ]
}

/// How far the writer was behind, for the error of a failed run.
fn behind(q: &Queue, sh: &Shared) -> String {
    let [channel, queue, bulk_channel, bulk_queue] = depths(q, sh);
    let now = Instant::now();
    let oldest = q.with(|q| {
        q.interactive.front().map(|p| {
            format!(
                "sent {:?} and scheduled {:?} before",
                now - p.meta.sent,
                now - p.meta.scheduled
            )
        })
    });
    format!(
        "{:?} into the run, the writer had {queue} commands queued and {channel} in the channel, \
         {bulk_queue} peer frames queued and {bulk_channel} in the channel; oldest waiting command: {}",
        now - sh.clock.t0,
        oldest.as_deref().unwrap_or("none")
    )
}

/// Where the writer thread's time went. The harness's own parts are
/// `prepare`, `apply` and `publish`.
#[derive(Default)]
pub(super) struct Busy {
    /// Waiting for an item.
    pub waiting: u64,
    /// From taking a command to calling the engine: the base, the request
    /// and any rebuilt draft.
    pub prepare: u64,
    /// The rebuilt drafts alone, inside `prepare`.
    pub redraft: u64,
    /// `Engine::command`.
    pub command: u64,
    /// `Engine::deliver_product_slice`.
    pub peer: u64,
    /// Its commits alone, inside `peer`.
    pub peer_commit: u64,
    pub slices: u64,
    pub frames: u64,
    /// Draining the subscriptions and applying their deltas.
    pub apply: u64,
    /// Reading the heads and publishing a snapshot.
    pub publish: u64,
}

pub(super) struct Lag {
    /// The writer loop, from the run's start.
    span: u64,
    /// At the writer's first turn after the schedule's end, or at its exit.
    at_end: Depths,
    at_end_past: u64,
    caps: Depths,
    high: Depths,
    pub drafts: u64,
}

impl Lag {
    pub fn value(&self, b: &Busy) -> Result<Value> {
        let harness = b.prepare + b.apply + b.publish;
        let other = self
            .span
            .checked_sub(b.waiting + harness + b.command + b.peer)
            .context("writer parts exceed its span")?;
        let share = |ns: u64| ns as f64 / self.span as f64;
        let [ic, iq, bc, bq] = self.high;
        let [ic_cap, iq_cap, bc_cap, bq_cap] = self.caps;
        let [ice, iqe, bce, bqe] = self.at_end;
        Ok(json!({
            "queues_high_water":{"interactive_channel":ic,"interactive_channel_cap":ic_cap,
                "interactive_queue":iq,"interactive_queue_cap":iq_cap,"bulk_channel":bc,
                "bulk_channel_cap":bc_cap,"bulk_queue":bq,"bulk_queue_cap":bq_cap,
                "note":"High-water marks. A channel's level counts a send blocked on a full channel."},
            "depth_at_schedule_end":{"interactive_channel":ice,"interactive_queue":iqe,
                "bulk_channel":bce,"bulk_queue":bqe,"sampled_past_end_ns":self.at_end_past,
                "note":"Read at the writer's first turn after the schedule's end, or at its exit if it was done before."},
            "writer":{"span_ns":self.span,"waiting_ns":b.waiting,"engine_command_ns":b.command,
                "peer_slice_ns":b.peer,"peer_commit_ns_in_slices":b.peer_commit,"peer_slices":b.slices,
                "peer_frames":b.frames,"prepare_ns":b.prepare,"redraft_ns_in_prepare":b.redraft,
                "apply_deltas_ns":b.apply,"publish_ns":b.publish,"other_ns":other,
                "busy_share":1.0-share(b.waiting),"engine_command_share":share(b.command),
                "peer_slice_share":share(b.peer),"harness_share":share(harness+other),
                "note":"The span runs from the run's start to the writer's exit. Other is checks, recording and queue handling. Waiting and the parts add up to the span."}}))
    }
}

pub(in crate::p5) struct Outcomes {
    pub stream: Vec<StreamRec>,
    pub cold: Vec<ColdRec>,
    pub generators: Vec<GenReport>,
    pub(super) lag: Lag,
}

pub(super) struct Sources<'a> {
    pub ctx: Ctx,
    pub halves: Vec<std::collections::BTreeSet<u32>>,
    pub replace: bool,
    pub params: &'a RunParams,
    pub meta: &'a SetupMeta,
    pub path: &'a Path,
    pub cold: Vec<DocId>,
    pub reader: ColdSource,
    /// Tiny queues, for the test of a slow writer.
    pub small: bool,
    /// The first generator panics, for the test of a failed thread.
    pub panic: bool,
}

pub(super) fn drive(
    host: &mut Host<'_>,
    sources: Sources<'_>,
    rec: &mut impl Recorder,
) -> Result<Outcomes> {
    let Sources {
        ctx,
        halves,
        replace,
        params: p,
        meta,
        path,
        cold,
        reader,
        small,
        panic,
    } = sources;
    let sh = &ctx.shared;
    let caps: Depths = if small {
        [4, 4, 4096, 8192]
    } else {
        [4096, 4096, 4096, 8192]
    };
    let [ic, iq, bc, bq] = caps.map(|n| n as usize);
    let q = &Arc::new(Queue::new(iq, bq));
    let (done, rx) = mpsc::channel();
    let (tx, bulk) = mpsc::sync_channel(bc);
    let (itx, interactive) = mpsc::sync_channel(ic);
    let drafts = Arc::new(Level::default());
    let sections = meta
        .imports
        .iter()
        .map(|s| load::Section {
            offset: s.offset,
            len: s.len,
        })
        .collect();
    let at = p
        .import_at_s
        .iter()
        .map(|&s| Duration::from_secs_f64(s))
        .collect();
    let interval = Duration::from_millis(p.cold_open_ms);
    thread::scope(|scope| {
        let mut guard = WriterGuard::new(sh.clone(), q.clone());
        let cold = scope.spawn(|| {
            watch(sh, "cold reader", || {
                worker::reader(sh.clone(), reader, cold, interval, p.lru, 182)
            })
        });
        let stream = scope.spawn(|| {
            watch(sh, "streamer", || {
                load::streamer(
                    sh.clone(),
                    path.join("imports.frames"),
                    sections,
                    at,
                    p.chunk_frames,
                    None,
                    tx,
                    rx,
                )
            })
        });
        let peer_relay = scope.spawn(move || {
            let _panic = Watch(sh, "peer relay");
            let _close = Close(q, true);
            for msg in bulk {
                let item = match msg {
                    BulkMsg::End(k) => Item::ImportEnd(k),
                    BulkMsg::Frame { frame, k, sent } => {
                        sh.bulk_chan.down();
                        Item::Peer(
                            frame,
                            OpMeta {
                                client: u16::MAX,
                                seq: 0,
                                class: Class::Import(k),
                                scheduled: sent,
                                woke: sent,
                                sent,
                                verified: sent,
                            },
                        )
                    }
                };
                if !q.push_bulk(item, sh) {
                    break;
                }
            }
        });
        let command_relay = scope.spawn(move || {
            let _panic = Watch(sh, "command relay");
            let _close = Close(q, false);
            for item in interactive {
                sh.interactive_chan.down();
                if !q.push_interactive(item, sh) {
                    break;
                }
            }
        });
        let mut threads = vec![];
        for (i, (c, whole)) in host.clients.iter().zip(halves).enumerate() {
            let (ctx, tx, w) = (ctx.clone(), itx.clone(), c.writer.clone());
            let tx = Sender {
                tx,
                whole,
                feedback: c.feedback.clone(),
                drafts: drafts.clone(),
                replace,
            };
            threads.push(scope.spawn(move || {
                let _panic = Watch(sh, "generator");
                assert!(!(panic && i == 0), "mutant panic-generator");
                if i < p.people {
                    load::person_to(ctx, i, i as u16, w, tx)
                } else {
                    load::agent_to(ctx, i - p.people, p.agents, i as u16, w, tx)
                }
            }));
        }
        drop(itx);
        let (at_end, at_end_past) = match write(host, q, meta, done, &drafts, rec) {
            Ok(end) => end,
            Err(e) => {
                let late = behind(q, sh);
                sh.fail(format!("{e:#}"));
                // Wake every queue so that every thread ends, then join them.
                drop(guard);
                for t in threads {
                    joined(t);
                }
                let _ = (joined(stream), joined(cold));
                let _ = (joined(peer_relay), joined(command_relay));
                // The first failure stopped the run. A later error in this
                // thread is its consequence.
                let why = sh.failure.lock().unwrap().clone().expect("a reason");
                return Err(e.context(late).context(why));
            }
        };
        let span = ns(sh.clock.t0.elapsed());
        let generators: Vec<_> = threads.into_iter().map(joined).collect();
        let (stream, cold) = (joined(stream), joined(cold));
        let _ = (joined(peer_relay), joined(command_relay));
        // A thread that failed or panicked recorded the first reason.
        if let Some(why) = sh.failure.lock().unwrap().clone() {
            bail!("{why}; {}", behind(q, sh));
        }
        let generators: Vec<_> = generators
            .into_iter()
            .collect::<Option<_>>()
            .context("a generator panicked")?;
        let stream = stream.context("the streamer panicked")??;
        let cold = cold.context("the cold reader panicked")??;
        guard.returned = true;
        ensure!(
            cold.len() as u128
                == (sh.clock.end - sh.clock.t0)
                    .as_nanos()
                    .div_ceil(interval.as_nanos()),
            "missing cold open"
        );
        ensure!(
            stream.len() == meta.imports.len()
                && stream
                    .iter()
                    .zip(&meta.imports)
                    .all(|(a, b)| a.frames == b.frames),
            "incomplete import"
        );
        Ok(Outcomes {
            stream,
            cold,
            generators,
            lag: Lag {
                span,
                at_end,
                at_end_past,
                caps,
                high: [
                    sh.interactive_chan.high_water(),
                    q.with(|q| q.interactive_max) as u64,
                    sh.bulk_chan.high_water(),
                    q.with(|q| q.bulk_max) as u64,
                ],
                drafts: drafts.high_water(),
            },
        })
    })
}

fn write(
    host: &mut Host<'_>,
    q: &Queue,
    meta: &SetupMeta,
    done: mpsc::Sender<(usize, Instant)>,
    drafts: &Level,
    rec: &mut impl Recorder,
) -> Result<(Depths, u64)> {
    let sh = host.sh;
    let mut at_end = None;
    let mut pending = VecDeque::new();
    let mut k = 0;
    let mut admitted = 0;
    let limits = DeliverySliceLimits {
        frames: MAX_OPS,
        bytes: BULK_BYTES,
        time: BULK_SLICE,
    };
    loop {
        let start = Instant::now();
        let more = !pending.is_empty() || q.wait();
        host.busy.waiting += ns(start.elapsed());
        if sh.is_failed() {
            bail!("the run was stopped");
        }
        let past = Instant::now().saturating_duration_since(sh.clock.end);
        if at_end.is_none() && (!more || !past.is_zero()) {
            at_end = Some((depths(q, sh), ns(past)));
        }
        if !more {
            break;
        }
        match next_work(q, &mut pending) {
            Work::Idle => (),
            Work::Entry(request) => {
                if let Some(whole) = &request.whole {
                    drafts.sub(whole.text.len() as u64);
                }
                host.execute(request, rec)?;
            }
            Work::ImportEnd(index) => {
                ensure!(
                    index == k && admitted == meta.imports[k].frames,
                    "missing import admissions"
                );
                done.send((k, Instant::now()))?;
                k += 1;
                admitted = 0;
            }
            Work::MorePeer => {
                let frames: Vec<_> = pending.iter().map(|(f, _)| f.as_slice()).collect();
                let end = Rc::new(Cell::new(None));
                let sink = end.clone();
                let begin = Rc::new(Cell::new(None));
                let from = begin.clone();
                let start = Instant::now();
                let slice = with_point_observer(
                    move |p, _| match p {
                        Point::CommitBegin => from.set(Some(Instant::now())),
                        Point::CommitEnd => sink.set(Some(Instant::now())),
                        _ => (),
                    },
                    || host.engine.deliver_product_slice(&frames, limits, &clock),
                )?;
                host.busy.peer += ns(start.elapsed());
                let committed = end.get().context("missing peer commit")?;
                let begun = begin.get().context("missing peer commit")?;
                host.busy.peer_commit += ns(committed - begun);
                host.busy.slices += 1;
                host.busy.frames += slice.consumed as u64;
                let commit = slice.commit.context("missing peer commit info")?;
                ensure!(
                    slice.consumed > 0
                        && slice.responses.len() == slice.consumed
                        && commit.admissions.len() == slice.consumed
                        && slice
                            .responses
                            .iter()
                            .all(|r| *r == Response::New(State::Admitted)),
                    "refused or incomplete import"
                );
                let start = Instant::now();
                host.viewers.apply(&commit, None, false)?;
                host.busy.apply += ns(start.elapsed());
                for (_, m) in pending.drain(..slice.consumed) {
                    ensure!(m.class == Class::Import(k), "wrong import");
                    rec.import(ns(committed - m.scheduled));
                    admitted += 1;
                }
            }
        }
    }
    ensure!(k == meta.imports.len(), "missing import completion");
    Ok(at_end.expect("sampled before the loop ends"))
}
