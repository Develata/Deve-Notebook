use super::*;
use deve_model::{
    ActorId, BranchId, Frontier, IntentId, NodeId, OpId, SignerKey,
    json::{Encode, Outgoing},
    request::{Command, CommandBase, CommandV1, EditInput, Splice},
};
use deve_protocol::{
    client::{Response, Session},
    limits::HostLimits,
};

const REPO: RepoId = RepoId([1; 32]);
const KEY: SignerKey = SignerKey([2; 32]);
const ID: RequestId = [3; 16];
const DIGEST: Digest = [4; 32];

fn edit() -> Command<'static> {
    Command::DocEdit {
        doc: NodeId([5; 32]),
        base: CommandBase {
            branch: BranchId::MAIN,
            base: Frontier::root(),
            intent: IntentId([6; 16]),
        },
        merge: false,
        input: EditInput::Splices(vec![
            Splice {
                pos: 0,
                len: 1,
                text: "",
            },
            Splice {
                pos: 1,
                len: 2,
                text: "",
            },
            Splice {
                pos: 2,
                len: 0,
                text: "a",
            },
        ]),
    }
}

// Use the public client session so the real private check::Expected runs on
// the round-tripped JSON, including method-specific error checks.
fn check(entry: bool, answer: Result<WriteAnswer, Error<'static>>) {
    let mut client = Session::new(REPO, Bytes(vec![]));
    client
        .start(&Call::Hello(Hello {
            version: 1,
            client: ClientInfo {
                name: "test".into(),
                version: "1".into(),
            },
            required_capabilities: Default::default(),
            repo: REPO,
            instance: Bytes(vec![]),
            descriptor: None,
        }))
        .unwrap();
    let hello = Reply::Hello(HelloResult {
        version: 1,
        capabilities: Default::default(),
        repo: REPO,
        instance: Bytes(vec![]),
        host_key: KEY,
        author: None,
        challenge: Bytes32([0; 32]),
        limits: HostLimits::default().wire,
    });
    client
        .receive(&Outgoing::Result("1", &hello).to_json())
        .unwrap();
    let call = if entry {
        Call::EntrySubmit(EntrySubmit {
            creating_key: KEY,
            request_id: ID,
            repo: REPO,
            digest: DIGEST,
            frames: Frames::new([&[][..]]).unwrap(),
        })
    } else {
        Call::Command(CommandCall {
            creating_key: KEY,
            request_id: ID,
            repo: REPO,
            digest: DIGEST,
            method_version: 1,
            command: CommandV1::new(ActorId([7; 32]), edit()).unwrap(),
        })
    };
    client.start(&call).unwrap();
    match answer {
        Ok(a) => {
            let r = if entry {
                Reply::EntrySubmit(a)
            } else {
                Reply::Command(a)
            };
            let text = Outgoing::Result("2", &r).to_json();
            assert!(
                matches!(client.receive(&text).unwrap(), Some(Response::Result(got)) if got == r)
            );
        }
        Err(error) => {
            let text = Outgoing::Error(Some("2"), &error).to_json();
            assert!(
                matches!(client.receive(&text).unwrap(), Some(Response::Error(got)) if got == error)
            );
        }
    }
    assert!(!client.closed());
}

fn sample(op_count: u64, detail_bytes: u64) -> store::Receipt {
    store::Receipt {
        repo: REPO,
        key: codec::RequestKey {
            creating_key: KEY,
            request_id: ID,
        },
        digest: DIGEST,
        state: codec::ReceiptState::Committed,
        op_count,
        detail_tag: 0,
        detail_bytes,
        fingerprint: [8; 32],
        inline_ops: (0..op_count.min(1024))
            .map(|i| codec::ReceiptOp {
                id: OpId::from_u64(i),
                new: i % 2 == 0,
            })
            .collect(),
        inline_detail: (detail_bytes <= 65536).then(|| vec![9; detail_bytes as usize]),
    }
}

#[test]
fn inline_boundaries_and_rejection() {
    for (ops, bytes) in [(1, 0), (1024, 65536), (1025, 65537)] {
        let r = sample(ops, bytes);
        let answer = terminal(Settlement::Receipt(r.clone()), REPO, None)
            .unwrap()
            .unwrap();
        let WriteOutcome::Receipt(w) = &answer.outcome else {
            panic!()
        };
        assert_eq!(w.op_count, ops);
        assert_eq!(w.detail_bytes, bytes);
        assert_eq!(w.fingerprint, r.fingerprint);
        assert_eq!(w.detail, r.inline_detail.map(Bytes));
        assert_eq!(w.ops.len(), r.inline_ops.len());
        for (a, b) in w.ops.iter().zip(r.inline_ops) {
            assert_eq!((a.op, a.new), (b.id, b.new));
        }
        check(true, Ok(answer));
    }
    let mut r = sample(0, 0);
    r.detail_tag = 1;
    let base = Some(NextBase::Unavailable(Unavailable { count: 0 }));
    check(false, terminal(Settlement::Receipt(r), REPO, base).unwrap());
    for failing in [
        None,
        Some(codec::Failing {
            index: 2,
            op: Some(OpId([7; 32])),
        }),
    ] {
        let mut r = sample(0, 0);
        r.state = codec::ReceiptState::Rejected {
            code: Code::MalformedFraming.name().into(),
            failing,
        };
        let answer = terminal(Settlement::Receipt(r), REPO, None)
            .unwrap()
            .unwrap();
        let WriteOutcome::Receipt(w) = &answer.outcome else {
            panic!()
        };
        assert_eq!(
            w.state,
            ReceiptState::Rejected(Rejection {
                code: Code::MalformedFraming,
                failing: failing.map(|f| FailingOp {
                    index: f.index,
                    op: f.op
                })
            })
        );
        check(true, Ok(answer));
    }
}

#[test]
fn settlement_errors_including_unreachable_empty_frames() {
    for (s, expected) in [
        (
            Settlement::RepositoryMismatch,
            Error::RepositoryMismatch(HostRepo { repo: REPO }),
        ),
        (
            Settlement::RequestConflict,
            Error::RequestConflict(Empty {}),
        ),
        (Settlement::NotInitialized, Error::NotInitialized(Empty {})),
        (
            Settlement::InitLedgerNotEmpty,
            Error::InitLedgerNotEmpty(Empty {}),
        ),
        // Frames is nonempty by construction, even for a zero-byte frame.
        (
            Settlement::EmptySignedEntry,
            invalid("frames", ParamRule::Length),
        ),
    ] {
        let result = terminal(s, REPO, None).unwrap();
        assert_eq!(result, Err(expected));
        check(true, result);
    }
}

#[test]
fn command_errors_stay_open() {
    use CommandSettlement::*;
    use InvalidParamsReason::*;
    let settled = |s| Ok(CommandAnswer::Settled(s));
    let field = |e| Ok(CommandAnswer::FieldError(e));
    for (source, expected) in [
        (
            settled(Unrecorded(Code::CommandNeedsHostSession)),
            Error::CommandNeedsHostSession(Empty {}),
        ),
        (
            settled(Unrecorded(Code::AuthorNotBound)),
            Error::AuthorNotBound(Empty {}),
        ),
        (
            settled(Unrecorded(Code::ClockUnavailable)),
            Error::ClockUnavailable(Empty {}),
        ),
        (
            settled(SignerFailed(DeviceSignError::SignRefused)),
            Error::SignRefused(Empty {}),
        ),
        (
            settled(SignerFailed(DeviceSignError::DeviceKeyUnavailable)),
            Error::DeviceKeyUnavailable(Empty {}),
        ),
        (
            field(FieldError::AliasReserved),
            Error::AliasReserved(Empty {}),
        ),
        (
            field(FieldError::SplicesOutOfOrder(2)),
            Error::SplicesOutOfOrder(SpliceIndex { index: 2 }),
        ),
        (
            field(FieldError::Unsupported),
            invalid("input.whole", ParamRule::Unsupported),
        ),
        (
            field(FieldError::InvalidParams(ReservedNode)),
            invalid("node", ParamRule::Field(ReservedNode)),
        ),
        (
            field(FieldError::InvalidParams(InvalidName)),
            invalid("name", ParamRule::Field(InvalidName)),
        ),
        (
            field(FieldError::InvalidParams(MessageTooLong)),
            invalid("message", ParamRule::Field(MessageTooLong)),
        ),
        (
            Err(CommandError::BuilderDefect("private detail")),
            Error::BuilderDefect(Empty {}),
        ),
    ] {
        let e = command(source).unwrap().unwrap_err();
        assert_eq!(e, expected);
        check(false, Err(e));
    }
}

#[test]
fn status_outcomes_reuse_the_receipt_summary() {
    use store::RequestStatus as Status;
    let r = sample(1025, 65537);
    for (source, outcome) in [
        (Status::Unknown, StatusOutcome::Unknown),
        (Status::Waiting, StatusOutcome::Waiting),
        (Status::RequestConflict, StatusOutcome::RequestConflict),
        (
            Status::Receipt(r.clone()),
            StatusOutcome::Receipt(Box::new(receipt(r).unwrap())),
        ),
    ] {
        assert_eq!(status(source).unwrap(), RequestStatusResult { outcome });
    }

    let mut bad = sample(0, 0);
    bad.state = codec::ReceiptState::Rejected {
        code: "not a recorded code".into(),
        failing: None,
    };
    assert!(matches!(
        status(Status::Receipt(bad)),
        Err(StoreError::StoreCorrupt(_))
    ));
}

#[test]
fn detail_page_answers() {
    use codec::Section;
    for (source, expected) in [
        (
            PageAnswer::RequestConflict,
            Error::RequestConflict(Empty {}),
        ),
        (
            PageAnswer::Unknown,
            Error::PageCursorInvalidReceiptChanged(Empty {}),
        ),
        (
            PageAnswer::Waiting,
            Error::PageCursorInvalidReceiptChanged(Empty {}),
        ),
        (
            PageAnswer::ReceiptChanged,
            Error::PageCursorInvalidReceiptChanged(Empty {}),
        ),
        (
            PageAnswer::NoSuchPage,
            invalid("page", ParamRule::NoSuchPage),
        ),
    ] {
        for section in [Section::Ops, Section::Detail] {
            assert_eq!(detail(source.clone(), section), Err(expected.clone()));
        }
    }
    let mut bytes = vec![7; 32];
    bytes.push(1);
    bytes.extend([8; 32]);
    bytes.push(0);
    assert_eq!(
        detail(PageAnswer::Page(bytes.clone()), Section::Ops)
            .unwrap()
            .content,
        DetailPage::Ops(vec![
            OpEntry {
                op: OpId([7; 32]),
                new: true
            },
            OpEntry {
                op: OpId([8; 32]),
                new: false
            },
        ])
    );
    assert_eq!(
        detail(PageAnswer::Page(bytes.clone()), Section::Detail)
            .unwrap()
            .content,
        DetailPage::Detail(Bytes(bytes))
    );
}

#[test]
fn malformed_pages_are_fatal_reads() {
    use codec::Section;
    for (section, bytes) in [
        (Section::Ops, vec![]),
        (Section::Ops, vec![0; 32]),
        (Section::Ops, vec![0; 34]),
        (Section::Ops, vec![2; 33]),
        (Section::Ops, vec![0; 1025 * 33]),
        (Section::Detail, vec![]),
        (Section::Detail, vec![0; 65537]),
    ] {
        assert_eq!(
            detail(PageAnswer::Page(bytes), section),
            Err(Error::StoreCorrupt(FatalDetail { outcome: None }))
        );
    }
}
