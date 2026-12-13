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

#[test]
fn p2d3_d44_counts_admissions_only_in_each_segment() {
    use super::report::Totals;
    use crate::spike2::frames::ChunkReader;
    use deve_ledger::store::{ReceiptState, Settlement};
    use deve_ledger::{Response, State, op_id, parse_frame};
    use deve_model::request::RequestV1;

    let f = Fixture::new("reach-denominator");
    let setup = read_setup(&f.dir.join("ledger.redb")).unwrap();
    let mut store = f.open();
    let doc = NodeId(parse_hex32(&setup.meta.hot[0].doc).unwrap());
    let w = super::calibrate::agent(&setup.meta).unwrap();
    let edit = |i, parents, pos| {
        w.text(
            &f.repo,
            doc,
            IntentId([i; 16]),
            parents,
            Payload::Insert {
                pos,
                text: "x".into(),
            },
        )
    };
    let warm = edit(
        11,
        store
            .heads(Target::Doc(doc), BranchId::MAIN)
            .unwrap()
            .into_iter()
            .collect(),
        0,
    );
    let window = edit(12, [warm.id].into_iter().collect(), 0);
    let rejected = edit(13, [window.id].into_iter().collect(), u32::MAX);
    let imp_a = edit(14, [window.id].into_iter().collect(), 0);
    let imp_b = edit(15, [imp_a.id].into_iter().collect(), 0);
    let missing = edit(16, [imp_b.id].into_iter().collect(), 0);
    let waiting = edit(17, [missing.id].into_iter().collect(), 0);
    let key = |n| RequestKey {
        creating_key: w.device.key,
        request_id: [n; 16],
    };
    let settle = |store: &mut Store, n, frames: &[&[u8]]| {
        let digest = RequestV1::signed_entry(f.repo.id, frames).unwrap().digest();
        store
            .settle_signed_entry(key(n), f.repo.id, digest, frames, &clock)
            .unwrap()
    };
    assert!(matches!(settle(&mut store, 1, &[&warm.frame]),
        Settlement::Receipt(r) if r.state == ReceiptState::Committed && r.inline_ops[0].new));
    assert!(
        matches!(settle(&mut store, 2, &[&warm.frame, &window.frame]),
        Settlement::Receipt(r) if r.state == ReceiptState::Committed && !r.inline_ops[0].new && r.inline_ops[1].new)
    );
    assert!(matches!(settle(&mut store, 3, &[&rejected.frame]),
        Settlement::Receipt(r) if matches!(r.state, ReceiptState::Rejected { .. })));
    assert!(
        matches!(settle(&mut store, 4, &[&waiting.frame]), Settlement::Waiting { missing: ids } if ids == [missing.id])
    );
    for signed in [&imp_a, &imp_b] {
        assert_eq!(
            store.deliver(&signed.frame, &clock).unwrap(),
            Response::New(State::Admitted)
        );
    }

    let path = f.dir.join("ledger-setup.frames");
    let mut input =
        ChunkReader::open(&path, 0, std::fs::metadata(&path).unwrap().len(), 64).unwrap();
    let mut setup_ids = Vec::new();
    while let Some(frames) = input.next_chunk().unwrap() {
        setup_ids.extend(frames.iter().map(|f| op_id(parse_frame(f).unwrap().body)));
    }
    let mut cut = store.metrics_snapshot().unwrap();
    let mut totals = Totals::default();
    for segment in ["setup", "warmup", "window", "import:a", "import:b"] {
        totals.segments.insert(segment.into(), Default::default());
    }
    for &id in &setup_ids {
        totals.add(&mut cut, id, "setup").unwrap();
    }
    for (n, segment) in [(1, "warmup"), (2, "window"), (3, "window"), (4, "window")] {
        let receipt = cut.signed_receipt(key(n)).unwrap();
        assert_eq!(receipt.is_none(), n == 4);
        totals
            .add_receipt(&mut cut, receipt.as_ref(), segment)
            .unwrap();
    }
    for (id, segment) in [(imp_a.id, "import:a"), (imp_b.id, "import:b")] {
        totals.add(&mut cut, id, segment).unwrap();
    }
    assert_eq!(cut.request_count().unwrap(), 4);
    assert_eq!(cut.states().unwrap(), [setup.meta.db_ops + 4, 0, 0, 0]);
    assert_eq!(totals.all.ops, setup.meta.db_ops + 4);

    let mut independent = store.metrics_snapshot().unwrap();
    let mut d44 = 0;
    for (segment, ids) in [
        ("setup", setup_ids.as_slice()),
        ("warmup", &[warm.id]),
        ("window", &[window.id]),
        ("import:a", &[imp_a.id]),
        ("import:b", &[imp_b.id]),
    ] {
        let [mut leaves, mut branches, mut logical] = [0, 0, 0];
        for &id in ids {
            let (_, [l, r]) = independent.index_op(id).unwrap();
            leaves += l[0] + r[0];
            branches += l[1] + r[1];
            logical += l[2] + r[2];
        }
        let bytes = 64 * ids.len() as u64 + 24 * leaves + 36 * branches;
        d44 += bytes;
        assert_eq!(
            serde_json::to_value(totals.segments[segment]).unwrap(),
            serde_json::json!({
                "ops": ids.len(), "new_leaves": leaves, "new_branches": branches,
                "d44_bytes": bytes, "logical_bytes": logical,
            })
        );
    }
    assert_eq!(serde_json::to_value(totals.all).unwrap()["d44_bytes"], d44);
}

#[test]
fn p2d3_import_op_samples_end_at_the_slice_commit() {
    use crate::spike2::shared::Class;
    use crate::spike2::writer::ImportRec;
    use deve_model::{NodeKind, NodeRef, TreeMove};

    let f = Fixture::new("import-op-sample");
    let mut setup = read_setup(&f.dir.join("ledger.redb")).unwrap();
    let mut store = f.open();
    let hot_doc = NodeId(parse_hex32(&setup.meta.hot[0].doc).unwrap());
    let initial = store.metrics_reader().text(hot_doc).unwrap().unwrap();
    let t = Instant::now() - Duration::from_secs(1);
    let mut cx = writer_context(
        t,
        hot_doc,
        store.heads(Target::Doc(hot_doc), BranchId::MAIN).unwrap(),
        initial.len() as u32,
    );
    let w = super::calibrate::agent(&setup.meta).unwrap();
    let create = w.op(
        &f.repo,
        Target::Tree,
        IntentId([11; 16]),
        store
            .heads(Target::Tree, BranchId::MAIN)
            .unwrap()
            .into_iter()
            .collect(),
        [w.grant].into_iter().collect(),
        Payload::Move(TreeMove {
            child: NodeRef::New(NodeKind::Doc),
            new_parent: NodeId::ROOT,
            name: "import.md".into(),
        }),
    );
    let imported = NodeId(create.id.0);
    cx.queues = Arc::new(Queues::new(512, 3));
    cx.imports.push((imported, "import".into()));
    setup.oracles.push(("import".into(), "x".into()));
    let edit = w.text(
        &f.repo,
        imported,
        IntentId([12; 16]),
        Default::default(),
        Payload::Insert {
            pos: 0,
            text: "x".into(),
        },
    );
    let expected_bytes = create.frame.len() + edit.frame.len();
    for (i, frame) in [create.frame, edit.frame].into_iter().enumerate() {
        let stamp = t + Duration::from_millis(i as u64 + 10);
        let meta = OpMeta {
            client: u16::MAX,
            seq: 0,
            class: Class::Import(0),
            scheduled: stamp,
            woke: stamp,
            sent: stamp,
            verified: stamp,
        };
        assert!(cx.queues.push_bulk(Item::Peer(frame, meta), &cx.shared));
    }
    assert!(cx.queues.push_bulk(Item::ImportEnd(0), &cx.shared));
    cx.queues.close(false);
    cx.queues.close(true);
    let mut report = WriterReport::default();
    let mut imports = [ImportRec::default()];
    write_load(
        &cx,
        &mut store,
        &mut [Rope::from_str(&initial)],
        &setup,
        &mut report,
        &mut RunEvidence::default(),
        &mut imports,
        None,
    )
    .unwrap();

    let samples = &report.groups["import_op"];
    assert_eq!(samples.len(), 2);
    let mut offset = 0;
    for batch in &report.batches {
        let timing = batch.slice_timing.unwrap();
        let committed = timing.commit_returned_ns.unwrap();
        assert!(timing.writer_ns >= timing.cut_ns + timing.finalize_ns + timing.commit_ns);
        let next = offset + batch.ops as usize;
        for (i, op) in samples[offset..next].iter().enumerate() {
            assert_eq!(op.scheduled_ns, (10 + (offset + i) as u64) * 1_000_000);
            assert_eq!(op.scheduled_ns + op.latency_ns, committed);
        }
        offset = next;
    }
    assert_eq!(offset, 2);
    assert_eq!(
        report
            .batches
            .iter()
            .map(|b| b.bytes as usize)
            .sum::<usize>(),
        expected_bytes
    );
    assert_eq!(imports[0].admitted, 2);
    assert!(imports[0].text_matches_oracle);
    assert_eq!(report.materialize["import_final"].len(), 1);
    assert_eq!(report.materialize["import_final_cold_replay"].len(), 1);
}
