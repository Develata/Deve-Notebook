//! A real rejected receipt, a waiting successor, and undo with and without
//! committed members. No retry and no synthetic engine answers.
use super::*;
use crate::{
    p5::{
        fixture::{Setup, ins},
        load::{
            commands::{Client, Host},
            corpus, offer, viewer,
        },
        run::Case,
    },
    spike2::{
        load::{Action, Base, Ctx, Draft, GenReport, Sender},
        worker,
    },
};
use deve_model::{IntentId, IntentKey, Payload};
use std::{
    sync::{atomic::Ordering, mpsc},
    time::{Duration, Instant},
};

/// What waits in the queue behind the refused key.
#[derive(Clone, Copy, PartialEq)]
enum Queued {
    /// Its successor, and the undo of both.
    Successor,
    /// The undo of the refused key alone, and a key after it.
    Undo,
    /// Keys in another document.
    Elsewhere,
    /// A splice and a whole draft on a version the store does not have. Both
    /// are refused before the list and the diff.
    Unknown,
}

#[test]
fn refused_burst_and_queued_successor() -> Result<()> {
    for queued in [
        Queued::Successor,
        Queued::Undo,
        Queued::Elsewhere,
        Queued::Unknown,
    ] {
        let case = Case {
            name: "conflict",
            smoke: true,
            judge: 96 << 20,
            view: 96 << 20,
            mutant: None,
            limits: None,
            traces: std::path::Path::new(""),
            rehearse: false,
        };
        let mut setup = Setup::new(case, false)?;
        let old = setup.string("abcde")?;
        let now = setup.text(Payload::Delete { pos: 2, len: 1 })?;
        setup.nodes(2, false)?;
        let other = deve_model::NodeId(setup.tree.0);
        let there = setup.push(setup.writer.text(
            &setup.repo,
            other,
            IntentId::from_u64(400),
            deve_model::Frontier::root(),
            ins(0, "xy"),
        ))?;
        let limits = deve_core::diff::DiffLimits::for_tests(1000, 1000);
        let mut fixture = setup.open(case, Some(limits))?;
        let hot = [fixture.doc, other];
        let mut clients = [Client::open(&mut fixture.e, fixture.writer.clone())?];
        let mut viewers = viewer::Viewers::open(&mut fixture.e, &hot)?;
        let sh = worker::start(
            &corpus::params(true, false, case.judge),
            vec![(vec![now], 4), (vec![there], 2)],
            1,
        );
        viewers.seed(&sh);
        let ctx = Ctx {
            shared: sh.clone(),
            repo: fixture.repo.clone(),
            hot: hot.to_vec(),
            seed: 182,
            undo_p: 1.,
            redo_p: 1.,
            burst_keys: (1, 2),
            long_branch_every: Duration::from_secs(8),
        };
        let (tx, rx) = mpsc::sync_channel(4);
        let sender = offer::Sender {
            tx,
            feedback: clients[0].feedback.clone(),
            whole: (queued == Queued::Unknown)
                .then_some(3)
                .into_iter()
                .collect(),
            drafts: Default::default(),
            replace: false,
        };
        let mut host = Host {
            engine: &mut fixture.e,
            viewers: &mut viewers,
            clients: &mut clients,
            sh: &sh,
            repo: fixture.repo.id,
            hot: &hot,
            skip: false,
            lose: false,
            slow: None,
            busy: Default::default(),
        };
        let mut g = GenReport::default();
        let intent = IntentId::from_u64(500);
        let undo = Action::Op(Payload::Undo {
            target: IntentKey {
                author: fixture.writer.author,
                intent,
            },
        });
        let key = |base, pos, text| (Class::Keystroke, base, Action::Op(ins(pos, text)));
        let mut schedule = vec![key(Base::Published(vec![old].into()), 2, "X")];
        match queued {
            Queued::Successor => {
                schedule.extend([key(Base::Own(1), 5, "Z"), (Class::Undo, Base::Own(2), undo)])
            }
            Queued::Undo => {
                schedule.extend([(Class::Undo, Base::Own(1), undo), key(Base::Own(2), 0, "N")])
            }
            Queued::Unknown => {
                let nowhere = std::sync::Arc::new(vec![deve_model::OpId([7; 32])]);
                let mut version = sh.hot[0].lock().unwrap().current.clone();
                version.frontier = nowhere.clone();
                schedule.extend([
                    (
                        Class::AgentBlock,
                        Base::Published(nowhere),
                        Action::Op(ins(0, "A")),
                    ),
                    (
                        Class::AgentBlock,
                        Base::Block(version),
                        Action::Op(ins(0, "B")),
                    ),
                ])
            }
            Queued::Elsewhere => schedule.extend([
                key(Base::Published(vec![there].into()), 1, "P"),
                key(Base::Own(2), 2, "Q"),
            ]),
        }
        let mut plan = vec![];
        for (j, (class, base, action)) in schedule.into_iter().enumerate() {
            let seq = j as u32 + 1;
            let scheduled = Instant::now();
            plan.push(plan::Planned {
                client: 0,
                seq,
                class,
                scheduled_ns: sh.clock.rel_ns(scheduled),
                signer: fixture.writer.device.key.0,
                id: plan::request_id(182, 0, seq),
            });
            let draft = Draft {
                hot: usize::from(queued == Queued::Elsewhere && seq > 1),
                intent: if class == Class::Undo {
                    IntentId::from_u64(501)
                } else {
                    intent
                },
                base,
                action,
                class,
                scheduled,
                woke: scheduled,
                seq,
            };
            assert_eq!(
                sender.submit(&ctx, &fixture.writer, draft, &mut g),
                Some(seq)
            );
        }
        let mut rec = Records::from_plan(plan, 1, 0, true, false)?;
        host.execute(rx.recv()?, &mut rec)?;
        let row = &rec.rows[0][0];
        assert_eq!(row.refusal.as_deref(), Some("GapBroken"));
        assert!(row.stale && row.command > 0 && row.returned >= row.command && row.latency == 0);
        assert_eq!(sh.resolved[0].load(Ordering::SeqCst), 1);
        // Only a view on the refused key is lost.
        assert!(sender.refresh(Some(1)));
        assert!(!sender.refresh(None) && !sender.refresh(Some(2)));
        let text_of = |hot: usize| {
            sh.hot[hot]
                .lock()
                .unwrap()
                .current
                .text
                .as_ref()
                .unwrap()
                .to_string()
        };
        let text = || text_of(0);
        assert_eq!(text(), "abde");
        if queued == Queued::Elsewhere {
            for _ in 0..2 {
                host.execute(rx.recv()?, &mut rec)?;
            }
            assert_eq!((text(), text_of(1)), ("abde".into(), "xPQy".into()));
            for row in &rec.rows[0][1..] {
                assert!(row.hot == 1 && !row.rebased && !row.stale && row.refusal.is_none());
            }
            viewers.check(&mut fixture.e)?;
            continue;
        }
        if queued == Queued::Unknown {
            for _ in 0..2 {
                host.execute(rx.recv()?, &mut rec)?;
            }
            let rows = &rec.rows[0];
            assert_eq!((rows[1].whole, rows[2].whole), (false, true));
            for (row, finding) in rows[1..].iter().zip(&rec.findings) {
                assert_eq!(row.refusal.as_deref(), Some("UnknownBase"));
                assert_eq!(finding["code"], "UnknownBase");
                assert!(!row.stale && row.diff_ns == 0);
            }
            assert_eq!((rec.findings.len(), rec.answers[0]), (2, (0, 3)));
            assert_eq!(text(), "abde");
            let mut summary = json!({});
            nv1::summarize(&rec.rows, 0, &mut vec![], &mut summary, true)?;
            assert_eq!(summary["diff"]["stop_reasons"]["one-sided"], 0);
            for group in ["agent_block_splices", "agent_block_whole"] {
                let refused = &summary["refusals"][group]["UnknownBase"];
                assert_eq!(refused["count"], 1, "{refused}");
                assert_eq!(refused["command"]["count"], 1, "{refused}");
                assert!(refused["phases"].get("Diff").is_none(), "{refused}");
            }
            viewers.check(&mut fixture.e)?;
            continue;
        }
        if queued == Queued::Undo {
            assert!(rec.findings.is_empty(), "a conflict is an answer");
            host.execute(rx.recv()?, &mut rec)?;
            let row = &rec.rows[0][1];
            assert_eq!(row.refusal.as_deref(), Some("EmptyUndo"));
            assert!(row.command > 0 && row.latency == 0);
            assert_eq!(rec.findings.len(), 1);
            assert_eq!(rec.findings[0]["code"], "EmptyUndo");
            assert_eq!(rec.findings[0]["class"], "undo");
            assert_eq!(text(), "abde");
            // The next key names the refused undo and is rebased.
            assert!(sender.refresh(Some(2)));
            host.execute(rx.recv()?, &mut rec)?;
            assert!(rec.rows[0][2].rebased && rec.rows[0][2].refusal.is_none());
            assert_eq!((text(), rec.answers[0]), ("Nabde".into(), (1, 2)));
            assert_eq!(rec.findings.len(), 1);
            viewers.check(&mut fixture.e)?;
            continue;
        }
        host.execute(rx.recv()?, &mut rec)?;
        assert_eq!(text(), "abdeZ");
        assert!(rec.rows[0][1].rebased && !rec.rows[0][1].stale);
        host.execute(rx.recv()?, &mut rec)?;
        assert_eq!(text(), "abde");
        assert_eq!(g.sent, 3);
        assert_eq!(sh.resolved[0].load(Ordering::SeqCst), 3);
        assert!(rx.try_recv().is_err());
        let mut summary = json!({});
        nv1::summarize(&rec.rows, 0, &mut vec![], &mut summary, true)?;
        let keys = &summary["counts"]["window"]["keystroke"];
        assert_eq!(keys["offered"], 2);
        assert_eq!(keys["committed"], 1);
        assert_eq!(keys["refused"], 1);
        let refusal = &summary["refusals"]["keystroke"]["GapBroken"];
        assert_eq!(refusal["command"]["count"], 1);
        assert!(refusal["phases"]["Authorization"].is_null());
        assert!(refusal["phases"]["Commit"]["sum_ns"].as_u64().unwrap() > 0);
        viewers.check(&mut fixture.e)?;
    }
    Ok(())
}

/// A writer that needs 60 ms more per command, behind queues of four, is
/// slower than the load. The run still completes and must show it.
#[test]
fn slow_writer_shows_its_lag() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("p5-slow-{}", std::process::id()));
    let _remove = crate::p5::fixture::Directory(dir.clone());
    corpus::prepare(&dir)?;
    let case = Case {
        name: "slow",
        smoke: true,
        judge: 96 << 20,
        view: 96 << 20,
        mutant: Some("slow-writer"),
        limits: None,
        traces: std::path::Path::new(""),
        rehearse: false,
    };
    let v = super::super::run(case, &dir, true)?;
    let n = |v: &Value| v.as_u64().context("a number");
    let high = &v["queues_high_water"];
    assert_eq!(high["interactive_queue"], 4);
    assert!(n(&high["interactive_channel"])? > 4, "{high}");
    // The queue empties between bursts, so the depth at the end can be zero.
    let end = &v["depth_at_schedule_end"];
    assert!(n(&end["interactive_queue"])? <= 4, "{end}");
    let drain = &v["drain"];
    let p = corpus::params(true, false, 0);
    let window = Duration::from_secs_f64(p.warmup_secs + 60. * p.minutes);
    assert_eq!(
        n(&drain["request_past_window_ns"])?,
        n(&drain["last_command_return_ns"])?.saturating_sub(window.as_nanos() as u64)
    );
    let w = &v["writer"];
    let parts = [
        "waiting_ns",
        "engine_command_ns",
        "peer_slice_ns",
        "prepare_ns",
        "apply_deltas_ns",
        "publish_ns",
        "other_ns",
    ];
    let mut sum = 0;
    for part in parts {
        assert!(n(&w[part])? > 0, "{part}");
        sum += n(&w[part])?;
    }
    assert_eq!(n(&w["span_ns"])?, sum);
    // The pauses are the harness's own time.
    assert!(n(&w["other_ns"])? >= 205 * 60_000_000);
    let pauses = 205.0 * 60e6 / n(&w["span_ns"])? as f64;
    assert!(w["busy_share"].as_f64().context("a share")? >= pauses);
    let mut commands = 0;
    for (class, lag) in v["lag"]["classes"].as_object().context("classes")? {
        let total = |key: &str| n(&lag[key]["sum_ns"]);
        let mut sum = 0;
        for part in [
            "scheduled_to_woken",
            "woken_to_sent",
            "sent_to_writer",
            "writer_prepare",
            "engine_command",
        ] {
            sum += total(part)?;
        }
        assert_eq!(total("scheduled_to_return")?, sum, "{class}");
        commands += n(&lag["count"])?;
    }
    assert_eq!(commands, 205);
    let keys = &v["lag"]["classes"]["keystroke"];
    assert!(n(&keys["sent_to_writer"]["max_ns"])? > 60_000_000);
    assert!(n(&keys["scheduled_to_woken"]["max_ns"])? > 60_000_000);
    let late = v["generators"].as_object().context("generators")?;
    assert!(
        late.values()
            .any(|g| g["max_send_delay_ns"].as_u64() > Some(60_000_000))
    );
    let memory = &v["harness_memory"];
    assert!(n(&memory["viewer_ropes"]["build_alloc_delta_bytes"])? > 0);
    assert!(n(&memory["cold_reader_cache"]["at_most_bytes"])? > 0);
    assert!(n(&memory["queued_whole_drafts_high_water_bytes"])? > 0);
    Ok(())
}
