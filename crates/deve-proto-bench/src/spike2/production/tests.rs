use super::plan::{check_requests, planned, request_id};
use super::writer::{RunEvidence, write_load};
use super::{clock, options, plan_digest, read_setup};
use crate::spike2::corpus::{SetupParams, client, parse_hex32, setup_with};
use crate::spike2::harness::RunParams;
use crate::spike2::ids::Repo;
use crate::spike2::load::Submit;
use crate::spike2::shared::{Clock, HotView, Item, Level, OpMeta, Queues, Shared, Snapshot};
use crate::spike2::writer::{WriterCtx, WriterReport};
use deve_ledger::store::{Store, codec::RequestKey};
use deve_model::{BranchId, IntentId, NodeId, OpId, Payload, Target};
use ropey::Rope;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

struct Fixture {
    dir: PathBuf,
    repo: Repo,
}

impl Fixture {
    fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("p2d3-{label}-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let params = SetupParams {
            cold_docs: 1,
            hot_short: 1,
            hot_traces: Vec::new(),
            imports: Vec::new(),
            people: 1,
            agents: 1,
            ..SetupParams::default()
        };
        setup_with(
            &params,
            &dir.join("ledger.redb"),
            &dir.join("imports.frames"),
            Path::new(""),
            Path::new(""),
            true,
        )
        .unwrap();
        Self {
            dir,
            repo: Repo::from_seed(params.seed),
        }
    }

    fn open(&self) -> Store {
        Store::open(&self.dir, self.repo.id, options(64 << 20), &clock).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn writer_context(t0: Instant, doc: NodeId, heads: Vec<OpId>, len: u32) -> WriterCtx {
    let shared = Arc::new(Shared {
        clock: Clock {
            t0,
            warm_end: t0 + Duration::from_secs(10),
            end: t0 + Duration::from_secs(40),
        },
        hot: vec![Mutex::new(HotView::new(Snapshot {
            at: t0,
            frontier: Arc::new(heads),
            len,
        }))],
        resolved: vec![AtomicU64::new(0), AtomicU64::new(0)],
        failed: AtomicBool::new(false),
        failure: Mutex::new(None),
        interactive_chan: Level::default(),
        bulk_chan: Level::default(),
    });
    let queues = Arc::new(Queues::new(512, 1));
    let (done, _) = mpsc::channel();
    WriterCtx {
        shared,
        queues,
        hot: [(doc, 0)].into(),
        hot_long: vec![false],
        imports: Vec::new(),
        done,
    }
}

#[test]
fn p2d3_last_agent_request_dropped_by_writer_fails_the_plan_even_with_equal_ropes() {
    let f = Fixture::new("missing-agent");
    let setup = read_setup(&f.dir.join("ledger.redb")).unwrap();
    let mut store = f.open();
    let doc = NodeId(parse_hex32(&setup.meta.hot[0].doc).unwrap());
    let initial = store.metrics_reader().text(doc).unwrap().unwrap();
    let mut ropes = vec![Rope::from_str(&initial)];
    let mut heads = store.heads(Target::Doc(doc), BranchId::MAIN).unwrap();
    let p = RunParams {
        warmup_secs: 10.0,
        minutes: 0.5,
        long_branch_every_s: 7.0,
        ..RunParams::plan(0)
    };
    let plan = planned(&setup.meta, &p);
    let omitted = plan.last().unwrap();
    assert_eq!(omitted.client, 1);
    let commitment = plan_digest(&setup.meta, &p).unwrap();
    let t0 = Instant::now() - Duration::from_secs(41);
    let cx = writer_context(t0, doc, heads.clone(), ropes[0].len_chars() as u32);
    for event in &plan {
        let who = if event.client == 0 {
            &setup.meta.people[0]
        } else {
            &setup.meta.agents[0]
        };
        let writer = client(
            setup.meta.params.seed,
            &who.label,
            OpId(parse_hex32(&who.grant).unwrap()),
        );
        let signed = writer.text(
            &f.repo,
            doc,
            IntentId([1; 16]),
            heads.iter().copied().collect(),
            Payload::Insert {
                pos: 0,
                text: "x".into(),
            },
        );
        heads = vec![signed.id];
        let scheduled = t0 + Duration::from_nanos(event.scheduled_ns);
        assert!(cx.queues.push_interactive(
            Item::Entry(Submit {
                frame: signed.frame,
                id: signed.id,
                target: signed.op.target,
                signer: signed.op.signer,
                following: Vec::new(),
                meta: OpMeta {
                    client: event.client,
                    seq: event.seq,
                    class: event.class,
                    scheduled,
                    woke: scheduled,
                    sent: scheduled,
                    verified: scheduled
                },
            }),
            &cx.shared
        ));
    }
    cx.queues.close(false);
    cx.queues.close(true);
    let mut report = WriterReport::default();
    let mut evidence = RunEvidence::default();
    write_load(
        &cx,
        &mut store,
        &mut ropes,
        &setup,
        &mut report,
        &mut evidence,
        &mut [],
        Some(omitted.id),
    )
    .unwrap();
    assert!(ropes[0] == store.metrics_reader().text(doc).unwrap().unwrap().as_str());
    assert!(report.anomalies.is_empty());
    let cut = store.metrics_snapshot().unwrap();
    assert_eq!(cut.request_count().unwrap(), (plan.len() - 1) as u64);
    assert!(
        cut.signed_receipt(RequestKey {
            creating_key: deve_model::SignerKey(omitted.signer),
            request_id: omitted.id
        })
        .unwrap()
        .is_none()
    );
    let failures = check_requests(&setup.meta, &p, &evidence.requests, &commitment).unwrap();
    assert_eq!(
        failures,
        [format!(
            "missing request {}:{} {:?}",
            omitted.client, omitted.seq, omitted.class
        )]
    );
}

#[test]
fn p2d3_two_frames_settle_once_and_release_ordered_viewer_changes() {
    let f = Fixture::new("multi-frame");
    let setup = read_setup(&f.dir.join("ledger.redb")).unwrap();
    let mut store = f.open();
    let doc = NodeId(parse_hex32(&setup.meta.hot[0].doc).unwrap());
    let initial = store.metrics_reader().text(doc).unwrap().unwrap();
    let mut ropes = vec![Rope::from_str(&initial)];
    let who = &setup.meta.agents[0];
    let w = client(
        setup.meta.params.seed,
        &who.label,
        OpId(parse_hex32(&who.grant).unwrap()),
    );
    let first = w.text(
        &f.repo,
        doc,
        IntentId([2; 16]),
        store
            .heads(Target::Doc(doc), BranchId::MAIN)
            .unwrap()
            .into_iter()
            .collect(),
        Payload::Insert {
            pos: 0,
            text: "甲".into(),
        },
    );
    let second = w.text(
        &f.repo,
        doc,
        IntentId([2; 16]),
        [first.id].into_iter().collect(),
        Payload::Insert {
            pos: 1,
            text: "𐀀".into(),
        },
    );
    let seed = setup.meta.params.seed;
    let key = RequestKey {
        creating_key: w.device.key,
        request_id: request_id(seed, 1, 1),
    };
    let ids = [first.id, second.id];
    let digest =
        deve_model::request::RequestV1::signed_entry(f.repo.id, &[&first.frame, &second.frame])
            .unwrap()
            .digest();
    let t = Instant::now();
    let cx = writer_context(
        t,
        doc,
        store.heads(Target::Doc(doc), BranchId::MAIN).unwrap(),
        ropes[0].len_chars() as u32,
    );
    assert!(cx.queues.push_interactive(
        Item::Entry(Submit {
            frame: first.frame,
            id: first.id,
            target: first.op.target,
            signer: first.op.signer,
            following: vec![second],
            meta: OpMeta {
                client: 1,
                seq: 1,
                class: crate::spike2::shared::Class::AgentEdit,
                scheduled: t,
                woke: t,
                sent: t,
                verified: t,
            },
        }),
        &cx.shared
    ));
    cx.queues.close(false);
    cx.queues.close(true);
    let mut report = WriterReport::default();
    let mut evidence = RunEvidence::default();
    write_load(
        &cx,
        &mut store,
        &mut ropes,
        &setup,
        &mut report,
        &mut evidence,
        &mut [],
        None,
    )
    .unwrap();
    assert_eq!(report.batches.len(), 1);
    assert_eq!(report.batches[0].ops, 2);
    assert_eq!(evidence.requests.len(), 1);
    assert_eq!(evidence.requests[0].ops, ids.map(|id| id.0));
    assert!(ropes[0] == format!("甲𐀀{initial}").as_str());
    assert!(ropes[0] == store.metrics_reader().text(doc).unwrap().unwrap().as_str());
    let cut = store.metrics_snapshot().unwrap();
    assert_eq!(cut.request_count().unwrap(), 1);
    assert_eq!(cut.signed_receipt(key).unwrap().unwrap().digest, digest);
}

#[test]
fn p2d3_committed_cut_reconciles_reach_bytes_with_final_tables() {
    let f = Fixture::new("reach-cut");
    let path = f.dir.join("ledger-setup.frames");
    let store = f.open();
    let mut cut = store.metrics_snapshot().unwrap();
    let mut frames = crate::spike2::frames::ChunkReader::open(
        &path,
        0,
        std::fs::metadata(&path).unwrap().len(),
        9,
    )
    .unwrap();
    let mut sum = [0; 3];
    let mut n = 0;
    while let Some(batch) = frames.next_chunk().unwrap() {
        for frame in batch {
            let id = deve_ledger::op_id(deve_ledger::parse_frame(&frame).unwrap().body);
            let (_, [left, right]) = cut.index_op(id).unwrap();
            for i in 0..3 {
                sum[i] += left[i] + right[i];
            }
            n += 1;
        }
    }
    let tables = cut.index_tables().unwrap();
    assert_eq!(cut.states().unwrap(), [n, 0, 0, 0]);
    assert!(sum[0] > 0 && sum[1] > 0);
    assert_eq!(
        sum[0] + sum[1],
        tables
            .iter()
            .filter(|(t, _)| t.ends_with("_node"))
            .map(|(_, s)| s[0])
            .sum::<u64>()
    );
    assert_eq!(sum[2], tables.iter().map(|(_, s)| s[1]).sum::<u64>());
}
