//! Compatibility goes through the production writer, including every
//! page of a rejection and the receipt-less RequestConflict case.
use super::*;
use deve_model::{
    ActorId, BranchId, Frontier, IntentId, NodeId,
    request::{Command, CommandBase, CommandMethod, EditInput, RequestV1, Splice},
};

fn base(n: u8) -> CommandBase {
    CommandBase {
        branch: BranchId::MAIN,
        intent: IntentId([n; 16]),
        base: Frontier::root(),
    }
}

fn edit(n: u8) -> Command<'static> {
    Command::DocEdit {
        doc: NodeId([7; 32]),
        base: base(n),
        merge: true,
        input: EditInput::Splices(vec![Splice {
            pos: 0,
            len: 0,
            text: "字\0😀",
        }]),
    }
}

fn cases() -> [(Command<'static>, Code, usize); 11] {
    let node = NodeId([8; 32]);
    let dst = NodeId([9; 32]);
    [
        (edit(1), Code::TooManyChanges, 8),
        (
            Command::UndoIntent {
                base: base(2),
                target_author: ActorId([4; 32]),
                target_intent: IntentId([5; 16]),
            },
            Code::EmptyUndo,
            0,
        ),
        (
            Command::TreeRename {
                node: NodeId([8; 32]),
                base: base(3),
                name: "dir😀",
            },
            Code::NameExists,
            17,
        ),
        (edit(4), Code::BaseConflictRunBroken, 2 * PAGE as usize + 3),
        (edit(5), Code::RequestConflict, 0),
        (
            Command::DocCreate {
                base: base(6),
                parent: dst,
                name: "doc",
            },
            Code::NameExists,
            0,
        ),
        (
            Command::DirCreate {
                base: base(7),
                parent: dst,
                name: "dir",
            },
            Code::NameExists,
            0,
        ),
        (
            Command::TreeMove {
                base: base(8),
                node,
                dst,
            },
            Code::NameExists,
            0,
        ),
        (
            Command::TreeRestore {
                base: base(9),
                node,
                dst,
            },
            Code::NameExists,
            0,
        ),
        (
            Command::TreeDelete {
                base: base(10),
                node,
            },
            Code::RequestConflict,
            0,
        ),
        (
            Command::RedoOps {
                base: base(11),
                targets: [OpId([11; 32])].into(),
            },
            Code::RequestConflict,
            0,
        ),
    ]
}

fn published(
    files: &Files,
    n: u8,
    command: Command<'_>,
    code: Code,
    length: usize,
) -> (Record, Vec<u8>, Option<Receipt>) {
    let id = [n; 16];
    let request = RequestV1::command(RepoId([1; 32]), ActorId([4; 32]), command).unwrap();
    let bytes = request.encode();
    let digest = request.digest();
    let detail: Vec<_> = (0..length).map(|i| (i % 251) as u8).collect();
    let mut r = code.detail_tag().map(|tag| Receipt {
        state: ReceiptState::Rejected(Rejection {
            code,
            failing: matches!(n, 1 | 6).then_some(FailingOp {
                index: 3,
                op: (n == 1).then_some(OpId([11; 32])),
            }),
        }),
        detail_tag: tag,
        detail: (length <= PAGE as usize).then(|| Bytes(detail.clone())),
        digest,
        request_id: id,
        ..receipt(length as u64)
    });
    let mut next = files.record(KEY, id, digest, &bytes, r.as_ref()).unwrap();
    if length > PAGE as usize {
        for page in detail.chunks(PAGE as usize) {
            next = next.unwrap().append(files, page).unwrap();
        }
        r.as_mut().unwrap().detail = Some(Bytes(detail));
    }
    assert!(next.is_none());
    let [record] = files.rejected().unwrap().try_into().unwrap();
    (record, bytes, r)
}

#[test]
fn reads_all_client_methods_and_optional_failure_ids() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    for (i, (command, code, length)) in cases().into_iter().enumerate() {
        let n = i as u8 + 1;
        let method = command.command_method();
        let (record, bytes, r) = published(&files, n, command, code, length);
        let kept = record.read().unwrap();
        assert_eq!(kept.repo, RepoId([1; 32]));
        assert_eq!(kept.key, KEY);
        assert_eq!(kept.id, [n; 16]);
        assert_eq!(kept.digest, deve_model::request::request_digest(&bytes));
        assert_eq!(kept.method, method);
        assert_eq!(
            kept.node,
            match method {
                CommandMethod::DocEdit => Some(NodeId([7; 32])),
                CommandMethod::DocCreate | CommandMethod::DirCreate => Some(NodeId([9; 32])),
                CommandMethod::TreeRename
                | CommandMethod::TreeMove
                | CommandMethod::TreeRestore
                | CommandMethod::TreeDelete => Some(NodeId([8; 32])),
                CommandMethod::UndoIntent | CommandMethod::RedoOps => None,
                _ => unreachable!(),
            }
        );
        assert_eq!(kept.code, code);
        assert_eq!(kept.request, bytes);
        assert_eq!(kept.receipt, r);
        let page = files.overview().unwrap();
        let [row] = page.rejected.as_slice() else {
            panic!("missing rejection for {method:?}");
        };
        assert_eq!(row.record, record);
        assert_eq!(
            (row.repo, row.method, row.node, row.code),
            (kept.repo, method, kept.node, code)
        );
        files.dispose(&record).unwrap();
    }
}

#[test]
fn every_reopen_checks_the_checksum_filename_version_and_request() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let (record, request, _) = published(&files, 1, edit(1), Code::TooManyChanges, 8);
    let bytes = fs::read(record.path()).unwrap();
    let body = checked(&bytes).unwrap();
    // Change only detail. The name and stored checksum still match.
    let mut damaged = bytes.clone();
    damaged[body.len() - 1] ^= 1;
    fs::write(record.path(), &damaged).unwrap();
    assert_eq!(
        record.read().unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(fs::read(record.path()).unwrap(), damaged);
    let other = Record(
        files
            .path()
            .join(filename(KEY, [2; 16], &bytes[body.len()..])),
    );
    fs::write(other.path(), &bytes).unwrap();
    assert!(other.read().is_err());

    // Give inner checks consistent names and checksums.
    let decode = |body: &[u8]| {
        let sum = deve_model::request::record_checksum(body);
        let r = Record(files.path().join(filename(KEY, [1; 16], &sum)));
        let mut data = body.to_vec();
        data.extend(sum);
        r.decode(&data).map(|_| ())
    };
    for n in 0..body.len() {
        assert!(decode(&body[..n]).is_err(), "prefix {n}");
    }
    let mut newer = body.to_vec();
    newer[HEADER.len() - 1] += 1;
    assert_eq!(
        decode(&newer).unwrap_err().kind(),
        io::ErrorKind::Unsupported
    );
    let mut bad = body.to_vec();
    let start = body
        .windows(request.len())
        .position(|w| w == request)
        .unwrap();
    bad[start - 9] ^= 1;
    assert!(decode(&bad).is_err(), "request digest");
    bad.clone_from_slice(body);
    bad[start - 8..start].fill(255);
    assert!(decode(&bad).is_err(), "oversized length");
    bad.clone_from_slice(body);
    bad[body.len() - 17] ^= 1;
    assert!(decode(&bad).is_err(), "wrong detail tag");
    bad.clone_from_slice(body);
    bad.extend([0]);
    assert!(decode(&bad).is_err(), "trailing bytes");
}

#[test]
fn a_valid_digest_cannot_raise_the_request_limit() {
    fn encoded(text: &str) -> Vec<u8> {
        let command = Command::DocEdit {
            base: base(1),
            doc: NodeId([7; 32]),
            merge: false,
            input: EditInput::Splices(vec![Splice {
                pos: 0,
                len: 0,
                text,
            }]),
        };
        RequestV1::command(RepoId([1; 32]), ActorId([4; 32]), command)
            .unwrap()
            .encode()
    }
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let limit = crate::submission::limit();
    let header = encoded("").len();
    for len in [limit, limit + 1] {
        let bytes = encoded(&"x".repeat(len - header));
        assert_eq!(bytes.len(), len);
        RequestV1::decode_command(&bytes).unwrap();
        let digest = deve_model::request::request_digest(&bytes);
        files.record(KEY, ID, digest, &bytes, None).unwrap();
        let [record] = files.rejected().unwrap().try_into().unwrap();
        if len == limit {
            assert_eq!(record.read().unwrap().request, bytes);
        } else {
            assert!(matches!(record.read(), Err(e) if e.kind() == io::ErrorKind::InvalidData));
        }
        files.dispose(&record).unwrap();
    }
}

#[test]
fn the_overview_does_not_copy_the_request_or_its_pages() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let (record, _, receipt) = published(
        &files,
        1,
        edit(1),
        Code::BaseConflictRunBroken,
        PAGE as usize + 1,
    );
    OWNED.set(0);
    let page = files.overview().unwrap();
    assert_eq!(page.rejected[0].code, Code::BaseConflictRunBroken);
    assert_eq!(OWNED.get(), 0);
    assert_eq!(record.read().unwrap().receipt, receipt);
    assert_eq!(OWNED.get(), 1);
}
