//! Private probes so neither failure injection nor diagnostics enlarge Engine.
#[cfg(feature = "testkit")]
#[path = "../../../../deve-ledger/tests/common/allocations.rs"]
mod allocations;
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
    BranchId, Frontier, IntentId, NodeId, OpId, Payload, SignerKey,
    request::{Command, RequestV1, Splice},
};
use std::cell::Cell;
use support::{World, actor, key, repo, seed};

thread_local! {
    static SIGNED: Cell<usize> = const { Cell::new(0) };
    #[cfg(feature = "testkit")]
    static UNARMED_CHECKS: Cell<usize> = const { Cell::new(0) };
}

/// The unarmed splice hook's own extent must not allocate or free.
#[cfg(feature = "testkit")]
pub(super) fn unarmed_allocates_nothing() -> impl Drop {
    struct Check(allocations::Counts);
    impl Drop for Check {
        fn drop(&mut self) {
            if !std::thread::panicking() {
                let after = allocations::snapshot();
                assert_eq!(
                    after.allocations, self.0.allocations,
                    "unarmed hook allocated"
                );
                assert_eq!(after.frees, self.0.frees, "unarmed hook freed memory");
                UNARMED_CHECKS.set(UNARMED_CHECKS.get() + 1);
            }
        }
    }
    Check(allocations::snapshot())
}

#[cfg(feature = "testkit")]
mod splice_hook {
    use super::*;
    use crate::FieldError;
    use deve_ledger::store::{Receipt, ReceiptState};

    fn edit(
        e: &mut Engine,
        doc: DocId,
        base: &CommandBase,
        id: u8,
        splices: &[(u32, u32, &str)],
        expected_calls: u64,
    ) -> CommandAnswer {
        let input = EditInput::Splices(
            splices
                .iter()
                .map(|&(pos, len, text)| Splice { pos, len, text })
                .collect(),
        );
        let request = RequestV1::command(
            repo("R1"),
            actor("P"),
            Command::DocEdit {
                doc,
                base: base.clone(),
                input,
                merge: false,
            },
        )
        .unwrap();
        let session = e.open_session(key("D2")).unwrap();
        let (answer, counts) =
            crate::with_hook_counts(|| e.command(&session, [id; 16], &request).unwrap());
        assert_eq!(counts.splices, expected_calls);
        answer
    }

    fn receipt(answer: CommandAnswer) -> Receipt {
        let CommandAnswer::Settled(CommandSettlement::Settled {
            settlement: Settlement::Receipt(r),
            ..
        }) = answer
        else {
            panic!("expected a receipt, got {answer:?}");
        };
        r
    }

    fn rejected(answer: CommandAnswer, code: Code) {
        assert_eq!(
            receipt(answer).state,
            ReceiptState::Rejected {
                code: code.name().into(),
                failing: None,
            }
        );
    }

    fn insert_x(e: &mut Engine, doc: DocId, base: &CommandBase) -> Receipt {
        let answer = edit(e, doc, base, 1, &[(1, 0, "x")], 1);
        assert!(matches!(
            answer,
            CommandAnswer::Settled(CommandSettlement::Settled {
                commit: Some(_),
                ..
            })
        ));
        let r = receipt(answer);
        assert_eq!(r.state, ReceiptState::Committed);
        r
    }

    #[test]
    fn copies_only_when_armed() {
        setup(vec![], |e, doc, base| {
            let checks = UNARMED_CHECKS.get();
            insert_x(e, doc, &base);
            assert_eq!(UNARMED_CHECKS.get(), checks + 1);
            assert_eq!(e.test_take_splices(), None);
        });
        setup(vec![], |e, doc, base| {
            e.test_arm_splices();
            let checks = UNARMED_CHECKS.get();
            insert_x(e, doc, &base);
            assert_eq!(UNARMED_CHECKS.get(), checks);
            assert_eq!(e.test_take_splices(), Some(vec![(0, 1, 0, 1, "x".into())]));
        });
    }

    // Only the caller can measure work before the armed check and through
    // the drop of all hook locals. A direct call must not claim that check.
    #[test]
    fn allocation_check_belongs_to_caller() {
        let checks = UNARMED_CHECKS.get();
        let ((), counts) = crate::with_hook_counts(|| record_splices(&[]));
        assert_eq!(counts.splices, 1);
        assert_eq!(UNARMED_CHECKS.get(), checks);
    }

    #[test]
    fn failed_check_does_not_count() {
        // Fail only the second assertion, after the allocation check passed.
        let owned = std::hint::black_box(String::from("x"));
        let checks = UNARMED_CHECKS.get();
        let result = std::panic::catch_unwind(|| {
            let _check = unarmed_allocates_nothing();
            drop(owned);
        });
        assert!(result.is_err());
        assert_eq!(UNARMED_CHECKS.get(), checks);
    }

    #[test]
    fn early_refusals_clear_without_counting() {
        let unknown = [OpId::from_u64(999)].into();
        for (armed, frontier, pos, code) in [
            (false, None, 9, Code::OutOfRange),
            (true, None, 9, Code::OutOfRange),
            (true, Some(unknown), 1, Code::UnknownBase),
            (true, Some(Frontier::root()), 1, Code::NodeNotInBase),
        ] {
            setup(vec![], |e, doc, mut base| {
                if armed {
                    e.test_arm_splices();
                    insert_x(e, doc, &base);
                }
                if let Some(f) = frontier {
                    base.base = f;
                }
                rejected(edit(e, doc, &base, 2, &[(pos, 0, "y")], 0), code);
                assert_eq!(e.test_take_splices(), None, "{code:?}, armed={armed}");
            });
        }
    }

    #[test]
    fn field_error_clears_before_prepare() {
        setup(vec![], |e, doc, base| {
            e.test_arm_splices();
            insert_x(e, doc, &base);
            assert_eq!(
                edit(e, doc, &base, 2, &[(2, 0, "y"), (1, 0, "z")], 0),
                CommandAnswer::FieldError(FieldError::SplicesOutOfOrder(1))
            );
            assert_eq!(e.test_take_splices(), None);
        });
    }

    #[test]
    fn replay_clears_without_preparing_again() {
        setup(vec![], |e, doc, base| {
            e.test_arm_splices();
            let first = insert_x(e, doc, &base);
            assert_eq!(receipt(edit(e, doc, &base, 1, &[(1, 0, "x")], 0)), first);
            assert_eq!(e.test_take_splices(), None);
        });
    }

    #[test]
    fn one_arm_records_each_edit_once() {
        setup(vec![], |e, doc, base| {
            e.test_arm_splices();
            insert_x(e, doc, &base);
            assert_eq!(e.test_take_splices(), Some(vec![(0, 1, 0, 1, "x".into())]));
            assert_eq!(e.test_take_splices(), None);

            let second = edit(e, doc, &base, 2, &[(3, 1, "雪"), (5, 0, "🦀")], 1);
            assert_eq!(receipt(second).state, ReceiptState::Committed);
            assert_eq!(
                e.test_take_splices(),
                Some(vec![(0, 3, 1, 3, "雪".into()), (1, 5, 0, 5, "🦀".into())])
            );
            assert_eq!(e.test_take_splices(), None);
        });
    }

    #[test]
    fn rearming_discards_pending_record() {
        setup(vec![], |e, doc, base| {
            e.test_arm_splices();
            insert_x(e, doc, &base);
            e.test_arm_splices();
            assert_eq!(e.test_take_splices(), None);
        });
    }

    #[test]
    fn base_conflict_keeps_normalized_splices() {
        setup(vec![], |e, doc, base| {
            e.test_arm_splices();
            insert_x(e, doc, &base);
            let conflict = edit(e, doc, &base, 2, &[(1, 0, "文")], 1);
            rejected(conflict, Code::BaseConflictGapBroken);
            assert_eq!(e.test_take_splices(), Some(vec![(0, 1, 0, 1, "文".into())]));
        });
    }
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
        e.test_fail_next_diff_check();
        let got = e.command(&s, k.request_id, &r);
        assert!(matches!(got, Err(CommandError::BuilderDefect(_))));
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

/// A stale edit's reads follow what came after its base, not the history
/// below it, and not the ancestors its base lists besides its maxima.
#[test]
fn stale_reads_follow_the_edits_since_the_base() {
    let letters = |n| {
        let x = Payload::Insert {
            pos: 0,
            text: "X".into(),
        };
        vec![x; n]
    };
    // Every change is a head of its own above the first insert.
    let reads = |changes: usize, known: usize, listed: bool| {
        let mut reads = None;
        setup(letters(changes), |e, doc, mut base| {
            let tip = e.test_reader().live_tip(&[(Target::Doc(doc), base.branch)]);
            let members: Vec<OpId> = tip.unwrap().heads[0].iter().copied().collect();
            assert_eq!(members.len(), changes);
            let first = base.base.iter().copied().collect::<Vec<_>>();
            base.base = members.into_iter().take(known).collect();
            if listed {
                base.base = base
                    .base
                    .iter()
                    .copied()
                    .chain(first)
                    .chain([OpId(doc.0)])
                    .collect();
            }
            let r = RequestV1::command(
                repo("R1"),
                actor("P"),
                Command::DocEdit {
                    doc,
                    base,
                    input: EditInput::Splices(vec![Splice {
                        pos: known as u32 + 5,
                        len: 1,
                        text: "",
                    }]),
                    merge: false,
                },
            )
            .unwrap();
            let s = e.open_session(key("D2")).unwrap();
            let before = e.test_command_reads();
            let answer = e.command(&s, [1; 16], &r).unwrap();
            assert!(matches!(
                answer,
                CommandAnswer::Settled(CommandSettlement::Settled {
                    commit: Some(_),
                    ..
                })
            ));
            let after = e.test_command_reads();
            reads = Some((
                after.bodies - before.bodies,
                after.membership - before.membership,
            ));
        });
        reads.unwrap()
    };
    // One edit since the base, over 4 and then 16 older ones.
    assert_eq!(reads(5, 4, false).0, reads(17, 16, false).0);
    // Sixteen edits since the base: a probe of each per member is 32 more.
    let (plain, padded) = (reads(17, 1, false), reads(17, 1, true));
    assert_eq!(plain.0, padded.0);
    assert!(padded.1 < plain.1 + 8, "{plain:?} {padded:?}");
}

#[test]
fn stale_edit_lists_once_and_names_only_for_a_refusal() {
    let x = Payload::Insert {
        pos: 4,
        text: "X".into(),
    };
    let d = Payload::Delete { pos: 1, len: 4 };
    // The list is asked for once per stale edit, whatever it holds; names
    // only by a refusal whose detail reaches a nameless run (D93): here,
    // the characters `d` deleted since the base, which held them.
    for (changes, spans, named, merge) in [
        (vec![x.clone()], vec![(1, 4)], 0, false),
        (vec![d.clone()], vec![(1, 4)], 1, false),
        (vec![x.clone(), d.clone()], vec![(3, 0)], 1, false),
        (vec![x.clone(), d.clone()], vec![(1, 1)], 1, false),
        (vec![x.clone(), d.clone()], vec![(0, 1)], 0, true),
        (vec![x.clone(), d.clone()], vec![(1, 2), (3, 2)], 0, true),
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
            let (answer, counts) =
                deve_ledger::store::with_hook_counts(|| e.command(&s, [1; 16], &r).unwrap());
            let CommandAnswer::Settled(CommandSettlement::Settled {
                settlement: Settlement::Receipt(r),
                ..
            }) = answer
            else {
                panic!()
            };
            let overlaps = spans.len() == 2;
            assert_eq!(
                r.detail_tag,
                match (merge, overlaps) {
                    (true, false) => 0,
                    (true, true) => 4,
                    (false, _) => 16,
                }
            );
            assert_eq!(counts.diff_since, 1, "{spans:?}");
            assert_eq!(counts.diff_since_named, named, "{spans:?}");
        });
    }
}
