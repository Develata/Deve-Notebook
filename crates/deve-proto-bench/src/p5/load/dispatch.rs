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
        shared::{Class, Item, OpMeta, Queues},
        worker::{self, ColdRec, ColdSource},
        writer::{BULK_BYTES, BULK_SLICE, MAX_OPS, WriterGuard},
    },
};
use anyhow::{Context, Result, ensure};
use deve_core::{Point, with_point_observer};
use deve_ledger::{Response, State, store::DeliverySliceLimits};
use deve_model::DocId;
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

pub(in crate::p5) struct Outcomes {
    pub stream: Vec<StreamRec>,
    pub cold: Vec<ColdRec>,
    pub generators: Vec<GenReport>,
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
    } = sources;
    let sh = &ctx.shared;
    let q = &Arc::new(Queue::new(4096, 8192));
    let (done, rx) = mpsc::channel();
    let (tx, bulk) = mpsc::sync_channel(4096);
    let (itx, interactive) = mpsc::sync_channel(4096);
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
        let cold = scope.spawn(|| worker::reader(sh.clone(), reader, cold, interval, p.lru, 182));
        let stream = scope.spawn(|| {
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
        });
        scope.spawn(move || {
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
        scope.spawn(move || {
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
                seen: Cell::new(0),
                replace,
            };
            threads.push(scope.spawn(move || {
                if i < p.people {
                    load::person_to(ctx, i, i as u16, w, tx)
                } else {
                    load::agent_to(ctx, i - p.people, p.agents, i as u16, w, tx)
                }
            }));
        }
        drop(itx);
        write(host, q, meta, done, rec)?;
        let generators = threads
            .into_iter()
            .map(|t| t.join().expect("generator panic"))
            .collect();
        let stream = stream.join().expect("streamer panic")?;
        let cold = cold.join().expect("reader panic")?;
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
        })
    })
}

fn write(
    host: &mut Host<'_>,
    q: &Queue,
    meta: &SetupMeta,
    done: mpsc::Sender<(usize, Instant)>,
    rec: &mut impl Recorder,
) -> Result<()> {
    let mut pending = VecDeque::new();
    let mut k = 0;
    let mut admitted = 0;
    let limits = DeliverySliceLimits {
        frames: MAX_OPS,
        bytes: BULK_BYTES,
        time: BULK_SLICE,
    };
    while !pending.is_empty() || q.wait() {
        match next_work(q, &mut pending) {
            Work::Idle => (),
            Work::Entry(request) => host.execute(request, rec)?,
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
                let slice = with_point_observer(
                    move |p, _| {
                        if p == Point::CommitEnd {
                            sink.set(Some(Instant::now()))
                        }
                    },
                    || host.engine.deliver_product_slice(&frames, limits, &clock),
                )?;
                let committed = end.get().context("missing peer commit")?;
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
                host.viewers.apply(&commit, None, false)?;
                for (_, m) in pending.drain(..slice.consumed) {
                    ensure!(m.class == Class::Import(k), "wrong import");
                    rec.import(ns(committed - m.scheduled));
                    admitted += 1;
                }
            }
        }
    }
    ensure!(k == meta.imports.len(), "missing import completion");
    Ok(())
}
