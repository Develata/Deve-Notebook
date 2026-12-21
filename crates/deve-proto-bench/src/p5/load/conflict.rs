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

#[test]
fn refused_burst_and_queued_successor() -> Result<()> {
    for partial in [true, false] {
        let case = Case {
            name: "conflict",
            smoke: true,
            judge: 96 << 20,
            view: 96 << 20,
            mutant: None,
            grid: false,
            pin: false,
        };
        let mut setup = Setup::new(case, false)?;
        let old = setup.string("abcde")?;
        let now = setup.text(Payload::Delete { pos: 2, len: 1 })?;
        let mut fixture = setup.open(case, None)?;
        let hot = [fixture.doc];
        let mut clients = [Client::open(&mut fixture.e, fixture.writer.clone())?];
        let mut viewers = viewer::Viewers::open(&mut fixture.e, &hot)?;
        let sh = worker::start(&corpus::params(true, case.judge), vec![(vec![now], 4)], 1);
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
            whole: Default::default(),
            seen: 0.into(),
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
        };
        let mut g = GenReport::default();
        let intent = IntentId::from_u64(500);
        let undo = Action::Op(Payload::Undo {
            target: IntentKey {
                author: fixture.writer.author,
                intent,
            },
        });
        let mut schedule = vec![(
            Class::Keystroke,
            Base::Published(vec![old].into()),
            Action::Op(ins(2, "X")),
        )];
        if partial {
            schedule.push((Class::Keystroke, Base::Own(1), Action::Op(ins(5, "Z"))));
        }
        schedule.push((Class::Undo, Base::Own(schedule.len() as u32), undo));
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
                hot: 0,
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
        assert!(sender.refresh(Some(1)));
        let text = || {
            sh.hot[0]
                .lock()
                .unwrap()
                .current
                .text
                .as_ref()
                .unwrap()
                .to_string()
        };
        assert_eq!(text(), "abde");
        if !partial {
            let error = host.execute(rx.recv()?, &mut rec).unwrap_err();
            assert!(error.to_string().contains("EmptyUndo"), "{error}");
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
