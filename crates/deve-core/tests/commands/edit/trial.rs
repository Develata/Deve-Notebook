use super::*;
use deve_core::{Subscription, TextChange, TextRun, ViewChanges, ViewDelta};
use deve_ledger::store::{CrashEvent, FramePlan, Limits, Prepared, with_crash_observer};
use std::{
    cell::Cell,
    rc::Rc,
    sync::{Arc, Mutex},
};

#[derive(Clone, Copy)]
enum Fault {
    Fail(usize),
    BadSignature,
    Hold,
    Wake,
}

struct Device {
    fault: Fault,
    attempted: Arc<Mutex<Vec<OpId>>>,
}
impl DeviceSigner for Device {
    fn public_key(&self) -> SignerKey {
        key("K")
    }
    fn sign_op_body(&self, body: &[u8]) -> Result<[u8; 64], DeviceSignError> {
        let mut seen = self.attempted.lock().unwrap();
        seen.push(op_id(body));
        match self.fault {
            Fault::Fail(n) if n == seen.len() => Err(DeviceSignError::DeviceKeyUnavailable),
            Fault::BadSignature | Fault::Wake if seen.len() == 3 => Ok(sign_op(&seed("D2"), body)),
            _ => Ok(sign_op(&seed("K"), body)),
        }
    }
}

/// The stream holds one event: `Z` inserted at 2, and nothing of the failed
/// request.
fn only_z(stream: &Subscription, id: OpId) {
    let event = stream.try_recv().unwrap();
    let admitted: Vec<OpId> = event.admissions.iter().map(|a| a.id).collect();
    assert_eq!(admitted, [id]);
    assert!(!event.reset);
    let insert = TextChange::Insert {
        pos: 2,
        run: TextRun {
            op: id,
            offset: 0,
            len: 1,
            author: actor("P"),
        },
        text: "Z".into(),
    };
    let view = ViewChanges {
        branch: MAIN,
        scope: Scope::Document(doc()),
        version: [id].into(),
        delta: ViewDelta::Text(vec![insert]),
    };
    assert_eq!(event.views, [view]);
    assert!(stream.try_recv().is_err());
}

fn exercise(fault: Fault) {
    let db = Db(tempfile::tempdir().unwrap());
    let mut options = Options::default();
    if matches!(fault, Fault::Hold) {
        options.limits = Limits {
            chars: 5,
            ..Limits::default()
        }
    }
    let mut store = Store::create(
        db.0.path(),
        &Descriptor {
            root_key: key("R"),
            nonce: [0; 16],
        },
        repo("R1"),
        options,
        CLOCK,
    )
    .unwrap();
    for name in ["g1", "gH", "c0", "t0"] {
        assert_eq!(
            store.deliver(&fixture(name), CLOCK).unwrap(),
            Response::New(State::Admitted)
        );
    }
    let b = world().id("t0");
    let mut first = world().get("tX").op.clone();
    first.signer = key("K");
    first.grant = Some(id(&fixture("gH")));
    first.auth_deps = [first.grant.unwrap()].into();
    first.intent = IntentId::from_u64(500);
    first.payload = ins(2, "3");
    let first = op_id(&encode(&first));
    let parked = peer(first, 901, ins(0, "!"));
    if matches!(fault, Fault::Wake) {
        assert_eq!(
            store.deliver(&parked, CLOCK).unwrap(),
            Response::New(State::Parked)
        );
    }
    let attempted = Arc::new(Mutex::new(vec![]));
    let mut e = Engine::new(
        store,
        db.0.path(),
        1 << 22,
        Box::new(Device {
            fault,
            attempted: attempted.clone(),
        }),
        Box::new(|| Some(1000)),
    )
    .unwrap();
    e.test_comparison(false, true);
    let stream = e.subscribe(MAIN, Scope::Document(doc())).unwrap();
    let before = read(&mut e);
    let tip = e.test_reader().live_tip(&[]).unwrap();
    let r = edit(b, false, &[(0, 0, "1"), (1, 0, "2"), (2, 0, "3")]);
    let applies = Rc::new(Cell::new(0));
    let seen = applies.clone();
    let outcome = with_crash_observer(
        move |event| {
            if matches!(
                event,
                CrashEvent::Barrier {
                    site: "trial_apply",
                    phase: "after",
                    ..
                }
            ) {
                seen.set(seen.get() + 1)
            }
        },
        false,
        || run(&mut e, req("K", 1), &r),
    );
    let attempts = attempted.lock().unwrap();
    assert_eq!(attempts[0], first);
    let failed = if let Fault::Fail(n) = fault {
        assert_eq!(attempts.len(), n);
        assert_eq!(applies.get(), n - 1);
        assert_eq!(
            outcome,
            CommandSettlement::SignerFailed(DeviceSignError::DeviceKeyUnavailable)
        );
        absent(&e, req("K", 1), &r);
        None
    } else {
        assert_eq!(attempts.len(), 3);
        // In the wake case the parked child's application is the third.
        assert_eq!(
            applies.get(),
            if matches!(fault, Fault::Wake) { 3 } else { 2 }
        );
        let got = receipt(outcome);
        let code = if matches!(fault, Fault::Hold) {
            Code::CapacityExceeded
        } else {
            Code::BadSignature
        };
        assert_eq!(
            got.state,
            ReceiptState::Rejected {
                code: code.name().into(),
                failing: Some(codec::Failing {
                    index: 2,
                    op: Some(attempts[2])
                })
            }
        );
        Some(got)
    };
    assert!(stream.try_recv().is_err());
    assert_eq!(read(&mut e), before);
    assert_eq!(e.test_reader().live_tip(&[]).unwrap(), tip);
    for &id in attempts.iter() {
        assert_eq!(e.test_reader().at_cut(|c| c.header(id)).unwrap(), None);
    }
    e.test_set_signer(Box::new(Signer("K")));
    let ok = success(&mut e, 2, &edit(b, false, &[(2, 0, "Z")]), 1);
    only_z(&stream, ok.inline_ops[0].id);
    assert_eq!(read(&mut e).text, "abZ");
    let mut e = db.reopen(e);
    persisted(&e, &ok);
    if let Some(failed) = failed {
        persisted(&e, &failed)
    } else {
        absent(&e, req("K", 1), &r)
    }
    assert_eq!(
        ids(&read(&mut e)),
        [(b, 0), (b, 1), (ok.inline_ops[0].id, 0)]
    );
    e.close().unwrap();
    let store = db.open();
    for id in attempts.iter() {
        assert_eq!(store.state(id).unwrap(), None)
    }
    assert!(!store.is_held(&doc()).unwrap());
    if matches!(fault, Fault::Wake) {
        assert_eq!(store.state(&id(&parked)).unwrap(), Some(State::Parked))
    }
}

#[test]
fn signer_failure_second() {
    exercise(Fault::Fail(2))
}
#[test]
fn signer_failure_last() {
    exercise(Fault::Fail(3))
}
#[test]
fn late_rejection() {
    exercise(Fault::BadSignature)
}
#[test]
fn capacity_hold() {
    exercise(Fault::Hold)
}
#[test]
fn wake_then_reject() {
    exercise(Fault::Wake)
}

/// Two ops given as they are, signed by `K`.
struct Given([Op; 2]);
impl FramePlan for Given {
    fn frame_count(&self) -> usize {
        2
    }
    fn body(&self, index: usize) -> deve_ledger::store::Result<Op> {
        Ok(self.0[index].clone())
    }
    fn sign(&mut self, _: usize, body: &[u8]) -> Result<[u8; 64], DeviceSignError> {
        Ok(sign_op(&seed("K"), body))
    }
}

/// T3's own case, which no correct builder makes: an `OutOfRange` on a parent
/// the first op created. The plan goes in below `Engine::command`.
#[test]
fn late_out_of_range() {
    let (db, mut e, b) = setup("ab");
    let stream = e.subscribe(MAIN, Scope::Document(doc())).unwrap();
    let before = read(&mut e);
    let tip = e.test_reader().live_tip(&[]).unwrap();
    let mut first = op(&e, b);
    first.parents = [b].into();
    first.auth_deps = Frontier::root();
    first.intent = IntentId::from_u64(500);
    first.payload = ins(2, "c");
    let mut late = first.clone();
    let made = op_id(&encode(&first));
    late.parents = [made].into();
    late.payload = ins(9, "d");
    let failing = op_id(&encode(&late));
    let plan = Given([first, late]);
    let settled = e.settle_command(req("K", 1), repo("R1"), [1; 32], CLOCK, |_| {
        Ok(Prepared::Plan {
            plan,
            detail: Detail::None.into(),
        })
    });
    assert_eq!(
        receipt(settled.unwrap()).state,
        ReceiptState::Rejected {
            code: "OutOfRange".into(),
            failing: Some(codec::Failing {
                index: 1,
                op: Some(failing),
            }),
        }
    );
    assert!(stream.try_recv().is_err());
    assert_eq!(read(&mut e), before);
    assert_eq!(e.test_reader().live_tip(&[]).unwrap(), tip);
    for id in [made, failing] {
        assert_eq!(e.test_reader().at_cut(|c| c.header(id)).unwrap(), None);
    }
    let ok = success(&mut e, 2, &edit(b, false, &[(2, 0, "Z")]), 1);
    only_z(&stream, ok.inline_ops[0].id);
    assert_eq!(read(&mut e).text, "abZ");
    let mut e = db.reopen(e);
    assert_eq!(read(&mut e).text, "abZ");
}
