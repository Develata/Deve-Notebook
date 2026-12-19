//! Private probes so neither failure injection nor diagnostics enlarge Engine.
#[path = "../../../../deve-ledger/tests/common/mod.rs"]
mod common;
#[path = "../../../../deve-ledger/tests/support/mod.rs"]
mod support;

use super::*;
use crate::{CommandAnswer, CommandError, DeviceSignError, DeviceSigner, Engine};
use deve_ledger::{
    Descriptor, Response, State, encode, encode_frame, op_id, sign_op,
    store::{CommandSettlement, Options, RequestStatus, Settlement, Store, codec::RequestKey},
};
use deve_model::{
    BranchId, IntentId, OpId, Payload, SignerKey,
    request::{Command, RequestV1, Splice},
};
use std::cell::Cell;
use support::{World, actor, key, repo, seed};

thread_local! {
    pub(super) static BAD_LENGTH: Cell<bool> = const { Cell::new(false) };
    pub(super) static QUERIES: Cell<usize> = const { Cell::new(0) };
    static SIGNED: Cell<usize> = const { Cell::new(0) };
}

struct Device;
impl DeviceSigner for Device {
    fn public_key(&self) -> SignerKey {
        key("D2")
    }
    fn sign_op_body(&self, body: &[u8]) -> std::result::Result<[u8; 64], DeviceSignError> {
        SIGNED.set(SIGNED.get() + 1);
        Ok(sign_op(&seed("D2"), body))
    }
}

fn setup(changes: Vec<Payload>, run: impl FnOnce(&mut Engine, DocId, CommandBase)) {
    let dir = tempfile::tempdir().unwrap();
    let w = World::build();
    let mut store = Store::create(
        dir.path(),
        &Descriptor {
            root_key: key("R"),
            nonce: [0; 16],
        },
        repo("R1"),
        Options::default(),
        &|| Some(0),
    )
    .unwrap();
    for name in ["g1", "g4", "c0"] {
        let f = w.get(name);
        store
            .deliver(&encode_frame(&f.body, &f.signature), &|| Some(0))
            .unwrap();
    }
    let mut op = w.get("t0").op.clone();
    let mut emit = |op: &deve_model::Op| -> OpId {
        let body = encode(op);
        let wire = encode_frame(&body, &sign_op(&seed("D1"), &body));
        assert_eq!(
            store.deliver(&wire, &|| Some(0)).unwrap(),
            Response::New(State::Admitted)
        );
        op_id(&body)
    };
    op.payload = Payload::Insert {
        pos: 0,
        text: "abcdef".into(),
    };
    let b = emit(&op);
    op.parents = [b].into();
    op.auth_deps = Frontier::root();
    for (i, payload) in changes.into_iter().enumerate() {
        op.intent = IntentId::from_u64(80 + i as u64);
        op.payload = payload;
        emit(&op);
    }
    let mut engine = Engine::with_diff_limits(
        store,
        dir.path(),
        0,
        Box::new(Device),
        Box::new(|| Some(0)),
        diff::DiffLimits::for_tests(10, 100),
    )
    .unwrap();
    run(
        &mut engine,
        NodeId(w.id("c0").0),
        CommandBase {
            branch: BranchId::MAIN,
            base: [b].into(),
            intent: IntentId::from_u64(600),
        },
    );
}

#[test]
fn diff_defect_aborts_without_stopping() {
    setup(vec![], |e, doc, base| {
        let r = RequestV1::command(
            repo("R1"),
            actor("P"),
            Command::DocEdit {
                doc,
                base,
                input: EditInput::Whole("abcde"),
                merge: false,
            },
        )
        .unwrap();
        let s = e.open_session(key("D2")).unwrap();
        let k = RequestKey {
            creating_key: s.key(),
            request_id: [1; 16],
        };
        let tip = e.test_reader().live_tip(&[]).unwrap();
        BAD_LENGTH.set(true);
        let got = e.command(&s, k.request_id, &r);
        BAD_LENGTH.set(false);
        assert!(matches!(
            got,
            Err(CommandError::Store(StoreError::StoreCorrupt("DiffDefect")))
        ));
        assert_eq!(SIGNED.get(), 0);
        assert_eq!(
            e.request_status(k, r.digest()).unwrap(),
            RequestStatus::Unknown
        );
        assert_eq!(tip, e.test_reader().live_tip(&[]).unwrap());
        assert!(matches!(
            e.command(&s, k.request_id, &r).unwrap(),
            CommandAnswer::Settled(CommandSettlement::Settled {
                commit: Some(_),
                ..
            })
        ));
        assert_eq!(SIGNED.get(), 1);
    });
}

#[test]
fn slot_trigger_zero_and_shared_once() {
    let x = Payload::Insert {
        pos: 4,
        text: "X".into(),
    };
    let d = Payload::Delete { pos: 1, len: 4 };
    for (changes, spans, calls, merge) in [
        (vec![x.clone()], vec![(1, 4)], 0, false),
        (vec![d.clone()], vec![(1, 4)], 0, false),
        (vec![x.clone(), d.clone()], vec![(3, 0)], 0, false),
        (vec![x.clone(), d.clone()], vec![(1, 1)], 0, false),
        (vec![x.clone(), d.clone()], vec![(0, 1)], 0, true),
        (vec![x.clone(), d.clone()], vec![(1, 2), (3, 2)], 1, true),
        (vec![x, d], vec![(1, 2), (3, 2)], 1, false),
    ] {
        setup(changes, |e, doc, base| {
            let input = EditInput::Splices(
                spans
                    .iter()
                    .map(|&(pos, len)| Splice {
                        pos,
                        len,
                        text: if len == 0 { "Y" } else { "" },
                    })
                    .collect(),
            );
            let r = RequestV1::command(
                repo("R1"),
                actor("P"),
                Command::DocEdit {
                    doc,
                    base,
                    input,
                    merge,
                },
            )
            .unwrap();
            let s = e.open_session(key("D2")).unwrap();
            QUERIES.set(0);
            let answer = e.command(&s, [1; 16], &r).unwrap();
            let CommandAnswer::Settled(CommandSettlement::Settled {
                settlement: Settlement::Receipt(r),
                ..
            }) = answer
            else {
                panic!()
            };
            assert_eq!(
                r.detail_tag,
                if merge {
                    if calls == 0 { 0 } else { 4 }
                } else {
                    16
                }
            );
            assert_eq!(QUERIES.get(), calls, "{spans:?}");
        });
    }
}
