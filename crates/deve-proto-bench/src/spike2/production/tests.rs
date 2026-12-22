use super::plan::{check_requests, planned, request_id};
use super::writer::{RunEvidence, write_load};
use super::{clock, options, plan_digest, read_setup};
use crate::spike2::corpus::{SetupParams, client, parse_hex32, setup_with};
use crate::spike2::harness::{
    CGROUP_MAX, DbMount, ExitReading, LaunchCgroup, LaunchFacts, RunParams, WorkerExit, assemble,
};
use crate::spike2::ids::Repo;
use crate::spike2::load::Submit;
use crate::spike2::receipt::{self, ContainerState, HostEvidence, Role, RunReceipt};
use crate::spike2::shared::{Clock, HotView, Item, Level, OpMeta, Queues, Shared, Snapshot};
use crate::spike2::worker::{PhaseReading, RawRun, Seal};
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

    fn save_setup(&self, setup: &super::setup::SetupFiles) {
        std::fs::write(
            self.dir.join("ledger-setup.json"),
            serde_json::to_vec(setup).unwrap(),
        )
        .unwrap();
    }

    // Feed the reporter a controlled receipt, without running the load or Docker.
    fn launch(&self, setup: &super::setup::SetupFiles, params: &RunParams) -> LaunchFacts {
        let db = self.dir.join("ledger.redb");
        let frames = self.dir.join("imports.frames");
        let cgroup = serde_json::from_value(serde_json::json!({
            "cgroup": "/test", "memory_max": CGROUP_MAX, "memory_swap_max": 0, "oom_kill": 0,
        }))
        .unwrap();
        let confirmation = receipt::OPERATOR_CONFIRMATION_LINES.join("\n");
        let host_evidence = HostEvidence {
            files: [
                (receipt::RUN_BOUND_FILES[0], "100".into()),
                (receipt::RUN_BOUND_FILES[1], "110".into()),
                (receipt::PMSET_WINDOW_FILE, "100 0\n110 0\n".into()),
                (receipt::OPERATOR_CONFIRMATION_FILE, confirmation),
                (
                    "docker-context.json",
                    r#"[{"Name":"desktop-linux","Endpoints":{"docker":{"Host":"unix:///test"}}}]"#
                        .into(),
                ),
                ("docker-version.txt", "Server: Docker Desktop".into()),
            ]
            .into_iter()
            .map(|(name, v)| (name.into(), v))
            .collect(),
            low_power_readings: receipt::PMSET_CUSTOM_FILES
                .into_iter()
                .map(|name| {
                    (
                        name.into(),
                        receipt::PMSET_PROFILES
                            .into_iter()
                            .map(|p| (p.into(), Some(false)))
                            .collect(),
                    )
                })
                .collect(),
            ..HostEvidence::default()
        };
        let mut audit = setup.audit.clone();
        audit["run_budgets"] = serde_json::json!({
            "text_budget_bytes": super::TEXT_BUDGET,
            "replica_budget_bytes": params.replica_budget,
            "redb_cache_bytes": Store::METRICS_REDB_CACHE_BYTES,
            "clone_budget_bytes": 0,
        });
        LaunchFacts {
            receipt: RunReceipt {
                schema: receipt::RUN_RECEIPT_SCHEMA.into(),
                phase: receipt::RECEIPT_FINAL.into(),
                timing: String::new(),
                timing_definition: String::new(),
                role: Role::Official,
                run_id: "test".into(),
                launched_unix: 100,
                ended_unix: 110,
                db: db.to_str().unwrap().into(),
                frames: frames.to_str().unwrap().into(),
                out: String::new(),
                raw: String::new(),
                params: params.clone(),
                replica_charge_coefficients: None,
                meta: setup.meta.clone(),
                host: serde_json::json!({"hostname":"test"}),
                build: crate::host::BuildInfo {
                    profile: "release".into(),
                    git_commit: None,
                    git_source_dirty: None,
                    rustc: None,
                    build_commit: None,
                },
                build_check: Some(Default::default()),
                official_preflight: vec![],
                linux: true,
                db_mount: Some(DbMount {
                    path: db.to_str().unwrap().into(),
                    device: "0:0".into(),
                    mount_point: "/test".into(),
                    fstype: "ext4".into(),
                    super_options: String::new(),
                }),
                frames_sha256: Some(crate::spike2::corpus::sha256_file(&frames).unwrap()),
                frames_file: None,
                input_failures: vec![],
                setup_audit: Some(audit),
                request_plan: Some(plan_digest(&setup.meta, params).unwrap()),
                launch_cgroup: LaunchCgroup { path: Some("/test".into()), at_launch: cgroup },
                worker_pid: 1,
                worker_cgroup_at_spawn: None,
                worker_cgroup_at_seal: None,
                handshake: "sealed".into(),
                exit_reading: Some(ExitReading { vm_hwm_bytes: Some(1), vm_rss_bytes: None }),
                exit_reading_before_close: None,
                worker_exit: WorkerExit { code: Some(0), signal: None },
                cgroup_end: serde_json::from_value(serde_json::json!({
                    "cgroup": "/test", "memory_max": CGROUP_MAX, "memory_swap_max": 0, "oom_kill": 0,
                })).unwrap(),
            },
            receipt_path: String::new(),
            raw_path: String::new(),
            raw_written: true,
            seal: Some(Seal { vm_hwm_bytes: Some(1), ..Seal::default() }),
            raw_errors: vec![],
            identity_failures: vec![],
            container_state: Some(ContainerState {
                id: Some("test".into()), exit_code: Some(0), ..ContainerState::default()
            }),
            host_evidence: Some(host_evidence),
            evidence_errors: vec![],
            cid: Some("test".into()),
        }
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
            #[cfg(feature = "engine")]
            text: None,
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
fn p2d3_last_agent_request_dropped_by_writer_invalidates_the_report() {
    let f = Fixture::new("missing-agent");
    let mut setup = read_setup(&f.dir.join("ledger.redb")).unwrap();
    setup.meta.people.clear();
    setup.meta.params = SetupParams::default();
    let mut store = f.open();
    let doc = NodeId(parse_hex32(&setup.meta.hot[0].doc).unwrap());
    let initial = store.metrics_reader().text(doc).unwrap().unwrap();
    let mut ropes = vec![Rope::from_str(&initial)];
    let initial_heads = store.heads(Target::Doc(doc), BranchId::MAIN).unwrap();
    let mut heads = initial_heads.clone();
    let p = RunParams {
        replica_budget: crate::spike2::LEDGER_RUN_REPLICA_BUDGET,
        ..RunParams::plan(0)
    };
    let plan = planned(&setup.meta, &p);
    let omitted = plan.last().unwrap();
    let t0 = Instant::now() - Duration::from_secs(1921);
    let mut cx = writer_context(t0, doc, heads.clone(), ropes[0].len_chars() as u32);
    cx.queues = Arc::new(Queues::new(plan.len(), 1));
    let w = super::calibrate::agent(&setup.meta).unwrap();
    let mut last = None;
    for event in &plan {
        let signed = w.text(
            &f.repo,
            doc,
            IntentId([1; 16]),
            heads.into_iter().collect(),
            Payload::Insert {
                pos: 0,
                text: "x".into(),
            },
        );
        heads = vec![signed.id];
        let scheduled = t0 + Duration::from_nanos(event.scheduled_ns);
        let item = || {
            Item::Entry(Submit {
                frame: signed.frame.clone(),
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
                    verified: scheduled,
                },
            })
        };
        assert!(cx.queues.push_interactive(item(), &cx.shared));
        if event.id == omitted.id {
            last = Some(item());
        }
    }
    cx.queues.close(false);
    cx.queues.close(true);
    let mut report = WriterReport::default();
    let mut evidence = RunEvidence {
        cache_control: Some([1, 1]),
        ..RunEvidence::default()
    };
    write_load(
        &cx,
        &mut store,
        &mut ropes,
        setup.meta.params.seed,
        &mut report,
        &mut evidence,
        &mut [],
        Some(omitted.id),
    )
    .unwrap();
    let viewer_matches = |store: &Store, rope: &Rope| {
        rope == store.metrics_reader().text(doc).unwrap().unwrap().as_str()
    };
    assert!(viewer_matches(&store, &ropes[0]));
    assert!(report.anomalies.is_empty());
    let cut = store.metrics_snapshot().unwrap();
    assert_eq!(cut.request_count().unwrap(), (plan.len() - 1) as u64);
    assert!(
        cut.signed_receipt(RequestKey {
            creating_key: deve_model::SignerKey(omitted.signer),
            request_id: omitted.id,
        })
        .unwrap()
        .is_none()
    );
    drop(cut);
    store.close().unwrap();

    let launch = f.launch(&setup, &p);
    let raw_for = |writer: WriterReport| {
        let hot_checks = vec![(setup.meta.hot[0].label.clone(), true)];
        RawRun {
            complete: true,
            counts: writer.production.as_ref().unwrap().counts.clone(),
            writer,
            warm_end_ns: 120_000_000_000,
            end_ns: 1_920_000_000_000,
            viewer: crate::spike2::worker::ViewerRec {
                at_load: hot_checks.clone(),
                at_end: hot_checks,
                ..Default::default()
            },
            ..RawRun::default()
        }
    };
    report.production = Some(evidence);
    let mut raw = raw_for(report);
    let missing = format!(
        "missing request {}:{} {:?}",
        omitted.client, omitted.seq, omitted.class
    );
    let (_, failures) = super::collect(&mut raw, &launch);
    assert_eq!(failures, std::slice::from_ref(&missing));
    let invalid = assemble(
        &p,
        &setup.meta,
        serde_json::from_value(serde_json::to_value(&raw).unwrap()).unwrap(),
        launch.clone(),
    );
    assert!(invalid.complete);
    assert_eq!(
        invalid.eligibility.reasons,
        [format!("the load is incomplete: {missing}")]
    );
    assert!(!invalid.correctness.passed);
    assert_eq!(invalid.production["validity"], "invalid");
    assert_eq!(invalid.production["d44_verdict"], "not_evaluated");

    // Same fixture, now with the missing request delivered and observed.
    let mut store = f.open();
    let cx = writer_context(t0, doc, initial_heads, ropes[0].len_chars() as u32);
    assert!(cx.queues.push_interactive(last.unwrap(), &cx.shared));
    cx.queues.close(false);
    cx.queues.close(true);
    let mut evidence = raw.writer.production.take().unwrap();
    write_load(
        &cx,
        &mut store,
        &mut ropes,
        setup.meta.params.seed,
        &mut raw.writer,
        &mut evidence,
        &mut [],
        None,
    )
    .unwrap();
    assert!(viewer_matches(&store, &ropes[0]));
    raw.counts = evidence.counts.clone();
    raw.writer.production = Some(evidence);
    assert_d44_report(&f, &raw, &launch, &store);
    store.close().unwrap();

    let valid = assemble(
        &p,
        &setup.meta,
        serde_json::from_value(serde_json::to_value(&raw).unwrap()).unwrap(),
        launch.clone(),
    );
    assert!(valid.correctness.passed);
    assert!(
        valid.eligibility.eligible,
        "{:?}",
        valid.eligibility.reasons
    );
    assert_eq!(valid.production["validity"], "valid");
    let mut wrong_budget = launch;
    wrong_budget.receipt.params.replica_budget += 1;
    let params = wrong_budget.receipt.params.clone();
    let wrong = assemble(&params, &setup.meta, raw, wrong_budget);
    assert!(wrong.correctness.passed);
    assert!(!wrong.plan_defaults);
    assert_eq!(wrong.eligibility.reasons.len(), 1);
    assert!(wrong.eligibility.reasons[0].starts_with("run parameters differ"));
    assert_eq!(wrong.production["validity"], "invalid");
}

fn assert_d44_report(f: &Fixture, raw: &RawRun, launch: &LaunchFacts, store: &Store) {
    use crate::spike2::frames::ChunkReader;
    use deve_ledger::{op_id, parse_frame};
    use serde_json::json;

    let path = f.dir.join("ledger-setup.frames");
    let mut journal = ChunkReader::open(&path, 0, path.metadata().unwrap().len(), 64).unwrap();
    let mut setup = Vec::new();
    while let Some(frames) = journal.next_chunk().unwrap() {
        setup.extend(frames.iter().map(|f| op_id(parse_frame(f).unwrap().body)));
    }
    let mut warmup = Vec::new();
    let mut window = Vec::new();
    for request in &raw.writer.production.as_ref().unwrap().requests {
        let ids = request.ops.iter().copied().map(OpId);
        if request.scheduled_ns < raw.warm_end_ns {
            warmup.extend(ids);
        } else {
            window.extend(ids);
        }
    }
    assert!(!warmup.is_empty() && warmup.len() != window.len());
    let report = super::report::committed_cut(raw, launch, store).unwrap();
    let mut cut = store.metrics_snapshot().unwrap();
    let mut whole = [0; 5];
    let mut maximum = [0; 5];
    let fields = |[ops, leaves, branches, bytes, logical]: [u64; 5]| {
        json!({"ops":ops, "new_leaves":leaves, "new_branches":branches,
            "d44_bytes":bytes, "logical_bytes":logical})
    };
    for (name, ids) in [("setup", setup), ("warmup", warmup), ("window", window)] {
        let mut segment = [0; 5];
        for id in ids {
            let (_, [left, right]) = cut.index_op(id).unwrap();
            let cost = [
                1,
                left[0] + right[0],
                left[1] + right[1],
                [left, right]
                    .iter()
                    .map(|[l, b, _]| 32 + 24 * l + 36 * b)
                    .sum(),
                left[2] + right[2],
            ];
            for (i, value) in cost.into_iter().enumerate() {
                segment[i] += value;
                whole[i] += value;
                maximum[i] = maximum[i].max(value);
            }
        }
        assert_eq!(report["segments"][name], fields(segment), "{name}");
    }
    assert!(whole[1] > 0 && whole[2] > 0 && whole[1] != whole[2]);
    assert_eq!(report["whole_stream"], fields(whole));
    assert_eq!(report["per_op_maximum"], fields(maximum));
    let [n, leaves, branches, bytes, _] = whole;
    let tables = cut.index_tables().unwrap();
    // Node widths distinguish leaves from branches without index_op. A
    // leaf memo's extra 8 bytes are in the op row, not the node table.
    let (node_rows, node_bytes) = tables
        .iter()
        .filter(|(name, _)| name.ends_with("_node"))
        .fold((0, 0), |(rows, bytes), (_, s)| (rows + s[0], bytes + s[1]));
    assert_eq!(node_rows, leaves + branches);
    assert_eq!(node_bytes, 26 * leaves + 43 * branches);
    let physical: u64 = tables.iter().map(|(_, s)| s[2] + s[3] + s[4]).sum();
    assert_eq!(report["new_leaves_per_op"], leaves as f64 / n as f64);
    assert_eq!(report["bytes_per_op"], bytes as f64 / n as f64);
    assert_eq!(report["redb_bytes"], physical);
    assert_eq!(
        report["within_d44_bounds"],
        leaves <= 4 * n && bytes <= 256 * n
    );
    assert_eq!(report["exceeds_4x"], physical > 4 * bytes);
}

#[test]
fn p2d3_request_plan_detects_extra_repeated_and_misattributed_requests() {
    use super::writer::RequestEvidence;
    let f = Fixture::new("bad-requests");
    let mut setup = read_setup(&f.dir.join("ledger.redb")).unwrap();
    setup.meta.people.clear();
    let p = RunParams::plan(0);
    let plan = planned(&setup.meta, &p);
    let commitment = plan_digest(&setup.meta, &p).unwrap();
    let mut evidence: Vec<_> = plan
        .iter()
        .enumerate()
        .map(|(i, event)| {
            let mut op = [0; 32];
            op[..8].copy_from_slice(&(i as u64).to_be_bytes());
            RequestEvidence {
                client: event.client,
                seq: event.seq,
                class: event.class,
                scheduled_ns: event.scheduled_ns,
                key: event.id,
                signer: event.signer,
                digest: [0; 32],
                fingerprint: [0; 32],
                batch: i,
                returned_ns: event.scheduled_ns,
                viewer_ns: event.scheduled_ns,
                pending_scan_ns: 0,
                ops: vec![op],
            }
        })
        .collect();
    assert!(
        check_requests(&setup.meta, &p, &evidence, &commitment)
            .unwrap()
            .is_empty()
    );
    let repeated = evidence[0].clone();
    let mut extra = evidence[1].clone();
    extra.key = [0; 16];
    evidence[0].scheduled_ns += 1;
    evidence.extend([repeated, extra]);
    assert_eq!(
        check_requests(&setup.meta, &p, &evidence, &commitment).unwrap(),
        [
            "misattributed or incomplete request 0:1",
            "extra or repeated request 0:1",
            "extra or repeated request 0:2"
        ],
    );
}

#[test]
fn p2d3_import_slice_refills_after_a_time_cut_until_the_next_slice_limit() {
    use super::writer::{Work, next_work};
    use crate::spike2::shared::Class;
    use crate::spike2::writer::{BULK_BYTES, MAX_OPS};

    let t = Instant::now();
    let cx = writer_context(t, NodeId::ROOT, vec![], 0);
    let check = |frame_bytes, limit: usize| {
        let queues = Queues::<Item>::new(1, limit + 3);
        for seq in 0..=limit + 1 {
            let meta = OpMeta {
                client: u16::MAX,
                seq: seq as u32,
                class: Class::Import(0),
                scheduled: t,
                woke: t,
                sent: t,
                verified: t,
            };
            assert!(queues.push_bulk(Item::Peer(vec![0; frame_bytes], meta), &cx.shared));
        }
        assert!(queues.push_bulk(Item::ImportEnd(0), &cx.shared));
        let mut pending = std::collections::VecDeque::new();
        assert!(matches!(next_work(&queues, &mut pending), Work::MorePeer));
        assert_eq!(pending.len(), limit);
        // Simulate a 4 ms cut consuming the first two frames of the offer.
        pending.drain(..2);
        assert!(matches!(next_work(&queues, &mut pending), Work::MorePeer));
        assert_eq!(
            pending
                .iter()
                .map(|(_, m)| m.seq as usize)
                .collect::<Vec<_>>(),
            (2..limit + 2).collect::<Vec<_>>()
        );
        pending.clear();
        assert!(matches!(
            next_work(&queues, &mut pending),
            Work::ImportEnd(0)
        ));
    };
    check(BULK_BYTES / 4, 4);
    check(1, MAX_OPS);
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
        setup.meta.params.seed,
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
fn p2d3_committed_cut_fails_closed_with_unattributed_revocation_bytes() {
    use std::io::Write;

    let f = Fixture::new("reach-revoke");
    let mut setup = read_setup(&f.dir.join("ledger.redb")).unwrap();
    let mut store = f.open();
    let grant = OpId(parse_hex32(&setup.meta.people[0].grant).unwrap());
    let revoke =
        crate::spike2::ids::revocation_op(&f.repo, [grant].into(), Default::default(), grant);
    assert_eq!(
        store.deliver(&revoke.frame, &clock).unwrap(),
        deve_ledger::Response::New(deve_ledger::State::Admitted)
    );
    let journal = f.dir.join("ledger-setup.frames");
    std::fs::OpenOptions::new()
        .append(true)
        .open(&journal)
        .unwrap()
        .write_all(&revoke.frame)
        .unwrap();
    setup.meta.db_ops += 1;
    setup.audit["setup"]["frames_sha256"] =
        serde_json::json!(crate::spike2::corpus::sha256_file(&journal).unwrap());
    let launch = f.launch(&setup, &RunParams::plan(0));
    let raw = RawRun {
        writer: WriterReport {
            production: Some(RunEvidence::default()),
            ..WriterReport::default()
        },
        ..RawRun::default()
    };
    let error = super::report::committed_cut(&raw, &launch, &store).unwrap_err();
    assert_eq!(
        error.to_string(),
        "full logical bytes disagree with the sum of final table rows"
    );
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

fn completed_import(label: &str) -> (Fixture, super::setup::SetupFiles, RunParams, RawRun) {
    use crate::spike2::corpus::{ImportSection, Oracle};
    use crate::spike2::load::StreamRec;
    use crate::spike2::shared::Class;
    use crate::spike2::writer::ImportRec;
    use deve_model::{NodeKind, NodeRef, TreeMove};

    let f = Fixture::new(label);
    let mut setup = read_setup(&f.dir.join("ledger.redb")).unwrap();
    setup.meta.params = SetupParams::default();
    let mut store = f.open();
    let hot_doc = NodeId(parse_hex32(&setup.meta.hot[0].doc).unwrap());
    let initial = store.metrics_reader().text(hot_doc).unwrap().unwrap();
    let p = RunParams {
        replica_budget: crate::spike2::LEDGER_RUN_REPLICA_BUDGET,
        ..RunParams::plan(1)
    };
    let warm_end_ns = 120_000_000_000;
    let arrival = crate::spike2::harness::import_arrivals_ns(&p, warm_end_ns)[0];
    let t = Instant::now() - Duration::from_nanos(arrival) - Duration::from_secs(1);
    let mut cx = writer_context(
        t,
        hot_doc,
        store.heads(Target::Doc(hot_doc), BranchId::MAIN).unwrap(),
        initial.len() as u32,
    );
    let w = super::calibrate::agent(&setup.meta).unwrap();
    setup.meta.people.clear();
    setup.meta.agents.clear();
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
    let (done, completed) = mpsc::channel();
    cx.done = done;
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
    std::fs::write(
        f.dir.join("imports.frames"),
        [create.frame.as_slice(), edit.frame.as_slice()].concat(),
    )
    .unwrap();
    setup.meta.imports.push(ImportSection {
        name: "import".into(),
        doc: crate::spike2::store::hex(&imported.0),
        offset: 0,
        len: expected_bytes as u64,
        frames: 2,
        oracle: Oracle {
            trace: "import".into(),
            sha256: String::new(),
            events: 1,
            agents: 1,
            end_content_rule: "required".into(),
            end_content_matched: true,
            replay_chars: 1,
        },
    });
    setup.audit["imports"] = serde_json::json!([{
        "oracle_text_sha256": crate::b3::sha256::hex(setup.oracles[0].1.as_bytes()),
    }]);
    f.save_setup(&setup);
    let frame_time = |i: usize| arrival + (10 + i as u64) * 1_000_000;
    for (i, frame) in [create.frame, edit.frame].into_iter().enumerate() {
        let stamp = t + Duration::from_nanos(frame_time(i));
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
    let mut evidence = RunEvidence {
        cache_control: Some([1, 1]),
        ..RunEvidence::default()
    };
    write_load(
        &cx,
        &mut store,
        &mut [Rope::from_str(&initial)],
        setup.meta.params.seed,
        &mut report,
        &mut evidence,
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
            assert_eq!(op.scheduled_ns, frame_time(offset + i));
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
    assert!(!imports[0].text_matches_oracle);
    assert_eq!(imports[0].chars, None);
    assert_eq!(imports[0].finish_ns, None);
    assert_eq!(imports[0].live_after_evict, None);
    assert!(report.materialize.is_empty());
    let (k, completed) = completed.try_recv().unwrap();
    let completed = cx.shared.clock.rel_ns(completed);
    assert_eq!(k, 0);
    assert!(
        completed
            >= report
                .batches
                .last()
                .unwrap()
                .slice_timing
                .unwrap()
                .commit_returned_ns
                .unwrap()
    );
    assert_eq!(
        imports[0].writer_ns,
        report
            .batches
            .iter()
            .map(|b| b.slice_timing.unwrap().writer_ns)
            .sum::<u64>()
    );
    store.close().unwrap();

    report.imports = imports.into();
    let counts = evidence.counts.clone();
    report.production = Some(evidence);
    let hot = setup.meta.hot[0].label.clone();
    let raw = RawRun {
        complete: true,
        warm_end_ns,
        end_ns: 1_920_000_000_000,
        counts,
        writer: report,
        viewer: crate::spike2::worker::ViewerRec {
            at_load: vec![(hot.clone(), true)],
            at_end: vec![(hot, true)],
            ..Default::default()
        },
        stream: vec![StreamRec {
            k,
            scheduled_ns: arrival,
            start_ns: arrival,
            completed_ns: completed,
            end_ns: completed,
            frames: 2,
            first_enqueued_ns: Some(frame_time(0)),
            live_before: 0,
            file_id: None,
        }],
        ..RawRun::default()
    };
    (f, setup, p, raw)
}

#[test]
fn p2d3_import_op_samples_end_at_the_slice_commit() {
    use crate::spike2::writer::KeyRec;

    let (f, mut setup, p, raw) = completed_import("import-op-sample");
    let arrival = raw.stream[0].scheduled_ns;
    let completed = raw.stream[0].completed_ns;
    let mut launch = f.launch(&setup, &p);
    let budgets = &mut launch.receipt.setup_audit.as_mut().unwrap()["run_budgets"];
    budgets["text_budget_bytes"] = serde_json::json!(123);
    budgets["redb_cache_bytes"] = serde_json::json!(456);
    let raw_json = serde_json::to_value(raw).unwrap();
    let meta = setup.meta.clone();
    let render = |value, launch: &LaunchFacts| {
        assemble(
            &p,
            &meta,
            serde_json::from_value(value).unwrap(),
            launch.clone(),
        )
    };
    let valid = render(raw_json.clone(), &launch);
    assert!(
        valid.correctness.passed,
        "{:?}",
        valid.production["failures"]
    );
    assert_eq!(valid.production["validity"], "valid");
    assert_eq!(valid.production["store"]["text_budget_bytes"], 123);
    assert_eq!(valid.production["store"]["redb_cache_bytes"], 456);
    assert_eq!(valid.memory["redb_cache_bytes"], 456);
    assert!(
        valid.production["viewer_checks"]["viewer_at_load"]
            .as_str()
            .unwrap()
            .contains("rope initialized from cold replay")
    );
    assert_eq!(
        valid.correctness.import_oracle,
        [("import".to_string(), true)]
    );
    assert_eq!(valid.imports[0].writer.as_ref().unwrap().chars, Some(1));
    assert_eq!(valid.imports[0].completed_s, Some(completed as f64 / 1e9));
    assert_eq!(
        valid.groups["import_op_whole_run"].as_ref().unwrap().count,
        2
    );
    assert_eq!(
        valid.keystroke_counts["ops_by_class"]["import_op"],
        serde_json::json!({"window":2,"whole_run":2})
    );
    assert_eq!(
        valid.production["d44_measurements"]["segments"]["import:import"]["ops"],
        2
    );

    // An oracle with a matching digest still has to equal the committed text.
    let mut raw: RawRun = serde_json::from_value(raw_json).unwrap();
    raw.writer.imports[0].text_matches_oracle = true;
    setup.oracles[0].1 = "y".into();
    setup.audit["imports"][0]["oracle_text_sha256"] =
        serde_json::json!(crate::b3::sha256::hex(b"y"));
    f.save_setup(&setup);
    launch.receipt.setup_audit.as_mut().unwrap()["imports"] = setup.audit["imports"].clone();
    let invalid = render(serde_json::to_value(&raw).unwrap(), &launch);
    assert!(!invalid.correctness.passed);
    assert!(invalid.eligibility.eligible);
    assert_eq!(invalid.production["validity"], "invalid");
    assert_eq!(
        invalid.correctness.import_oracle,
        [("import".to_string(), false)]
    );
    // Exercise the breakdown with a record, so a zero-filled placeholder is detectable.
    raw.writer.keystrokes.push(KeyRec {
        scheduled_ns: arrival,
        latency_ns: 1,
        generate_ns: 0,
        wake_ns: 0,
        verify_ns: 1,
        queue_ns: 0,
        batch_ns: 0,
        hot: 0,
        client: 0,
        seq: 1,
    });
    let invalid = render(serde_json::to_value(raw).unwrap(), &launch);
    for key in [
        "keystroke_verify",
        "batch_bulk_apply",
        "batch_interactive_commit",
        "batch_bulk_materialize",
    ] {
        assert_eq!(invalid.breakdowns[key], None);
    }
    assert!(invalid.breakdowns["batch_bulk_commit"].is_some());
    assert!(invalid.fsync_share.is_null());
    assert_eq!(invalid.correctness.round_trip, None);
    assert_eq!(invalid.correctness.past_walks, None);
    for key in [
        "past_walks",
        "walks_document",
        "walks_grant",
        "walks_revert",
        "writer_cold_loads",
    ] {
        assert_eq!(
            invalid.correctness.validator.get(key),
            Some(&serde_json::Value::Null)
        );
    }
    assert_eq!(
        invalid.production["unmeasured_fields"]["note"],
        "not measured on the production path"
    );
    assert!(
        invalid.production["unmeasured_fields"]["fields"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!("breakdowns.materialize_import_final*"))
    );
}

#[test]
fn p2d3_report_reserves_official_verdicts_for_qualified_official_runs() {
    let (f, setup, p, raw) = completed_import("report-role");
    let raw = serde_json::to_vec(&raw).unwrap();
    let render = |launch: &LaunchFacts| {
        assemble(
            &p,
            &setup.meta,
            serde_json::from_slice(&raw).unwrap(),
            launch.clone(),
        )
    };
    let assert_gates = |art: &crate::spike2::harness::Artifact, verdict, classification| {
        for gate in ["keystroke_materialization_p95", "whole_process_peak"] {
            assert_eq!(art.gates[gate].verdict, verdict);
            assert_eq!(art.production[gate]["classification"], classification);
        }
    };
    let mut launch = f.launch(&setup, &p);
    let official = render(&launch);
    assert!(official.eligibility.eligible);
    assert_eq!(official.production["validity"], "valid");
    let within_bounds = official.production["d44_measurements"]["within_d44_bounds"]
        .as_bool()
        .unwrap();
    assert_eq!(
        official.production["d44_verdict"],
        if within_bounds { "pass" } else { "fail" },
    );
    assert_gates(&official, "observed", "observed");

    let confirmation = launch
        .host_evidence
        .as_mut()
        .unwrap()
        .files
        .remove(receipt::OPERATOR_CONFIRMATION_FILE)
        .unwrap();
    let unconfirmed = render(&launch);
    assert_eq!(unconfirmed.production["validity"], "invalid");
    assert_eq!(unconfirmed.production["d44_verdict"], "not_evaluated");
    assert_gates(&unconfirmed, "not_evaluated", "diagnostic");

    // A successful check of the dirty candidate binds the overlay to the binary.
    launch.receipt.role = Role::Diagnostic;
    launch.receipt.build_check.as_mut().unwrap().receipt = Some(receipt::BuildReceipt {
        schema: receipt::BUILD_RECEIPT_SCHEMA.into(),
        commit: "0".repeat(40),
        clean: false,
        candidate_source_sha256: Some("a".repeat(64)),
        rustc: None,
        cargo: None,
        profile: "release".into(),
        binary_path: "/test".into(),
        binary_sha256: "b".repeat(64),
        made_unix: 100,
        build_command: String::new(),
    });
    let diagnostic = render(&launch);
    assert!(diagnostic.complete && diagnostic.correctness.passed);
    assert!(!diagnostic.eligibility.eligible);
    assert_eq!(diagnostic.eligibility.reasons.len(), 1);
    assert_eq!(
        diagnostic.production["validity"],
        "diagnostic_checks_passed"
    );
    assert_eq!(diagnostic.production["d44_verdict"], "not_evaluated");
    assert_eq!(
        diagnostic.production["d44_measurements"]["within_d44_bounds"],
        within_bounds,
    );
    assert_eq!(
        diagnostic.production["d44_measurements"]["classification"],
        "diagnostic",
    );
    assert_gates(&diagnostic, "not_evaluated", "diagnostic");

    let mut failing_diagnostic = launch.clone();
    failing_diagnostic.receipt.cgroup_end.memory_swap_peak = Some(4096);
    let invalid = render(&failing_diagnostic);
    assert!(!invalid.correctness.passed);
    assert_eq!(invalid.production["validity"], "invalid");
    assert_eq!(invalid.production["d44_verdict"], "not_evaluated");
    assert_gates(&invalid, "not_evaluated", "diagnostic");

    launch.receipt.role = Role::Official;
    launch
        .host_evidence
        .as_mut()
        .unwrap()
        .files
        .insert(receipt::OPERATOR_CONFIRMATION_FILE.into(), confirmation);
    let official_with_overlay = render(&launch);
    assert_eq!(official_with_overlay.production["validity"], "invalid");
    assert_eq!(
        official_with_overlay.production["d44_verdict"],
        "not_evaluated"
    );
    assert_gates(&official_with_overlay, "not_evaluated", "diagnostic");
}

#[test]
fn p2d3_tampered_import_oracle_file_invalidates_the_report() {
    let (f, mut setup, p, raw) = completed_import("tampered-import-oracle");
    let launch = f.launch(&setup, &p);
    let raw = serde_json::to_vec(&raw).unwrap();
    let render = || {
        assemble(
            &p,
            &setup.meta,
            serde_json::from_slice(&raw).unwrap(),
            launch.clone(),
        )
    };
    assert_eq!(render().production["validity"], "valid");
    setup.oracles[0].1 = "y".into();
    setup.audit["imports"][0]["oracle_text_sha256"] =
        serde_json::json!(crate::b3::sha256::hex(b"y"));
    f.save_setup(&setup);

    let invalid = render();
    assert_eq!(invalid.production["validity"], "invalid");
    assert_eq!(invalid.production["d44_verdict"], "not_evaluated");
    assert_eq!(
        invalid.production["failures"],
        serde_json::json!([
            "import oracle: oracle text SHA-256 differs from the launch receipt for import"
        ]),
    );
}

#[test]
fn p2d3_report_carries_memory_peaks_before_the_end_check() {
    let f = Fixture::new("pre-end-check-memory");
    let setup = read_setup(&f.dir.join("ledger.redb")).unwrap();
    let p = RunParams::plan(0);
    let mut launch = f.launch(&setup, &p);
    let seal = launch.seal.as_mut().unwrap();
    seal.vm_hwm_bytes = Some(8192);
    seal.allocator_run_peak_bytes = 6000;
    let raw = RawRun {
        phases: vec![PhaseReading {
            phase: "before_end_check".into(),
            vm_hwm_bytes: Some(4096),
            alloc_run_peak_bytes: 3000,
            ..PhaseReading::default()
        }],
        ..RawRun::default()
    };
    let report = assemble(&p, &setup.meta, raw, launch);
    assert_eq!(report.memory["worker_vm_hwm_before_end_check_bytes"], 4096);
    assert_eq!(
        report.memory["allocator_whole_run_peak_before_end_check_bytes"],
        3000
    );
    assert_eq!(report.memory["worker_vm_hwm_bytes"], 8192);
    assert_eq!(report.memory["allocator_whole_run_peak_bytes"], 6000);
}
