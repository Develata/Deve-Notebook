use super::*;
use crate::files::tests::Scratch;
use deve_model::{
    ActorId, BranchId, IntentId, NodeKind, OpId,
    request::{CommandBase, record_checksum},
};

const REPO: RepoId = RepoId([9; 32]);

pub(in crate::files) fn sample(id: u8, repo: RepoId, command: TreeCommand) -> (TreeEntry, Vec<u8>) {
    let author = ActorId([1; 32]);
    let branch = BranchId::MAIN;
    let base = CommandBase {
        branch,
        intent: IntentId([id; 16]),
        base: [OpId([4; 32])].into(),
    };
    let req = RequestV1::command(repo, author, command.wire(base)).unwrap();
    let digest = req.digest();
    let bytes = req.encode();
    (
        TreeEntry {
            id: [id; 16],
            seq: u64::from(id),
            repo,
            store: Bytes(vec![255, 1]),
            key: SignerKey([2; 32]),
            author,
            branch,
            command,
            state: TreeState::Open,
            digest,
            size: bytes.len(),
        },
        bytes,
    )
}

fn create(kind: NodeKind) -> TreeCommand {
    TreeCommand::Create {
        kind,
        name: "😀".into(),
        parent: NodeId::ROOT,
    }
}

fn seal(mut body: Vec<u8>) -> Vec<u8> {
    body.extend(record_checksum(&body));
    body
}

#[test]
fn every_method_and_state_preserves_the_exact_request() {
    let node = NodeId::from_u64(5);
    let dst = NodeId::from_u64(6);
    for action in [
        create(NodeKind::Dir),
        create(NodeKind::Doc),
        TreeCommand::Rename {
            node,
            name: "a".repeat(255),
        },
        TreeCommand::Move { node, dst },
        TreeCommand::Delete { node },
        TreeCommand::Restore { node, dst },
    ] {
        let (mut row, bytes) = sample(1, REPO, action);
        use TreeState::*;
        for state in [
            Open,
            Abandoned,
            Done(node),
            Refused("RequestConflict".into()),
            Refused("NameExists".into()),
            Unknown,
            NotCarriedOut,
            ShownUnknown,
            Held("DigestMismatch".into()),
        ] {
            row.state = state;
            let mut data = vec![];
            encode(&mut data, &row, &bytes).unwrap();
            let (restored, raw) = decode(&data).unwrap();
            assert_eq!(restored, row);
            assert_eq!(raw, bytes);
        }
    }
}

#[test]
fn checksum_version_lengths_digest_and_namespace_are_all_checked() {
    let (row, bytes) = sample(1, REPO, create(NodeKind::Doc));
    let mut data = vec![];
    encode(&mut data, &row, &bytes).unwrap();
    for n in 0..data.len() {
        data[n] ^= 1;
        assert!(decode(&data).is_err(), "byte {n}");
        data[n] ^= 1;
    }
    data.truncate(data.len() - 32);
    for n in 0..data.len() {
        assert!(decode(&seal(data[..n].to_vec())).is_err(), "prefix {n}");
    }
    // Store length, request length, repository and digest. Bypass the outer
    // checksum so each of the inner checks has to do its own work.
    for at in [1, 10, 42, 100, 132, data.len() - 1] {
        let mut bad = data.clone();
        bad[at] ^= 255;
        assert!(decode(&seal(bad)).is_err(), "offset {at}");
    }
    data.push(0);
    assert!(decode(&seal(data)).is_err());
    let node = NodeId::from_u64(3);
    let (mut row, bytes) = sample(2, REPO, TreeCommand::Delete { node });
    for state in [
        TreeState::Done(NodeId::ROOT),
        TreeState::Done(NodeId::from_u64(4)),
        TreeState::Refused("not a code".into()),
    ] {
        row.state = state;
        let mut data = vec![];
        encode(&mut data, &row, &bytes).unwrap();
        assert!(decode(&data).is_err());
    }
}

#[test]
fn offline_commands_are_ordered_private_and_partitioned() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let store = files.claim_commands(REPO).unwrap();
    assert!(matches!(files.claim_commands(REPO), Err(FileError::Locked)));
    let other = RepoId([8; 32]);
    let owner = files.claim_commands(other).unwrap();
    let (mut a, bytes) = sample(3, REPO, create(NodeKind::Dir));
    let (b, second) = sample(2, REPO, create(NodeKind::Doc));
    let (c, third) = sample(3, other, create(NodeKind::Dir));
    a.seq = 1;
    a.store = Bytes(vec![7]);
    store.give(&a, &bytes).unwrap();
    store.give(&b, &second).unwrap();
    owner.give(&c, &third).unwrap();
    assert!(store.give(&c, &third).is_err());
    assert!(owner.change(&a, TreeState::Abandoned).is_err());
    assert!(store.give(&a, &bytes).is_err());
    assert_eq!(owner.list().unwrap().entries, [c]);
    assert_eq!(
        files.commands(REPO).unwrap().entries,
        [a.clone(), b.clone()]
    );
    assert!(store.shown(&a).is_err());
    let file = store.path(a.id);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }
    let done = store
        .change(&a, TreeState::Done(NodeId::from_u64(8)))
        .unwrap();
    let left = store.change(&b, TreeState::Unknown).unwrap();
    assert!(store.change(&a, TreeState::Abandoned).is_err());
    drop(store);
    let store = files.claim_commands(REPO).unwrap();
    assert_eq!(store.list().unwrap().entries, [done.clone(), left.clone()]);
    store.shown(&done).unwrap();
    assert!(!file.exists());
    store.shown(&left).unwrap();
    let kept = store.list().unwrap().entries.pop().unwrap();
    assert_eq!(kept.state, TreeState::ShownUnknown);
    store
        .read(&kept, |raw| {
            assert_eq!(raw, second);
            Ok(())
        })
        .unwrap();
}

#[test]
fn unreadable_commands_stay_and_do_not_hide_good_entries() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let store = files.claim_commands(REPO).unwrap();
    let (a, bytes) = sample(1, REPO, create(NodeKind::Doc));
    store.give(&a, &bytes).unwrap();
    let good = store.path(a.id);
    let mut future = fs::read(&good).unwrap();
    future.truncate(future.len() - 32);
    future[1] = 2;
    let future = seal(future);
    let bad = [2, 3, 4, 5].map(|n| store.path([n; 16]));
    fs::write(&bad[0], b"short").unwrap();
    fs::write(&bad[1], &future).unwrap();
    fs::copy(&good, &bad[2]).unwrap();
    fs::create_dir(&bad[3]).unwrap();
    let list = store.list().unwrap();
    assert_eq!(list.entries, [a]);
    assert_eq!(list.unreadable, bad);
    assert_eq!(fs::read(&bad[1]).unwrap(), future);
    assert!(bad.iter().all(|p| p.exists()));
}

#[test]
fn publication_and_acknowledgement_follow_the_directory_barriers() {
    use Step::*;
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let store = files.claim_commands(REPO).unwrap();
    let (row, bytes) = sample(1, REPO, create(NodeKind::Doc));
    let steps = [Create, Write { covers: false }, Flush, Publish, Barrier];
    for cut in steps {
        let mut trace = Vec::new();
        let fail = store.publish(&row, Some(&bytes), |step| {
            trace.push(step);
            if step == cut {
                return Err(io::ErrorKind::StorageFull.into());
            }
            Ok(())
        });
        assert_eq!(fail.unwrap_err().kind(), io::ErrorKind::StorageFull);
        assert_eq!(trace, steps[..trace.len()]);
        let entries = store.list().unwrap().entries;
        assert_eq!(entries.len(), usize::from(matches!(cut, Publish | Barrier)));
        if let Some(got) = entries.first() {
            assert_eq!(got, &row);
            let mut gone = Vec::new();
            store
                .publish(got, None, |step| {
                    gone.push(step);
                    Ok(())
                })
                .unwrap();
            assert_eq!(gone, [Remove(row.id), Barrier]);
        }
    }
    #[cfg(unix)]
    {
        use crate::files::tests::SYNCS;
        SYNCS.take();
        store.give(&row, &bytes).unwrap();
        let calls = SYNCS.take();
        assert_eq!(calls.len(), 2);
        assert!(calls[0].is_file() && calls[1].is_dir());
    }
}

mod model;

#[test]
fn state_bytes_are_fixed() {
    use TreeState::*;
    let (mut row, request) = sample(1, REPO, create(NodeKind::Doc));
    // v1 state tags, node and length-prefixed UTF-8 codes, independent
    // of the encoder. The checksum covers this suffix too.
    let node = NodeId([b'n'; 32]);
    let states: [(TreeState, &[u8]); 8] = [
        (Open, b"\x00"),
        (Abandoned, b"\x01"),
        (Done(node), b"\x02nnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnn"),
        (
            Refused("NameExists".into()),
            b"\x03\0\0\0\0\0\0\0\x0aNameExists",
        ),
        (Unknown, b"\x04"),
        (NotCarriedOut, b"\x05"),
        (ShownUnknown, b"\x06"),
        (
            Held("DigestMismatch".into()),
            b"\x07\0\0\0\0\0\0\0\x0eDigestMismatch",
        ),
    ];
    let prefix = 2 + 8 + 32 + 8 + 2 + 32 + 16 + 32 + 8 + request.len();
    for (state, bytes) in states {
        row.state = state;
        let mut actual = vec![];
        encode(&mut actual, &row, &request).unwrap();
        let mut body = actual[..prefix].to_vec();
        body.extend_from_slice(bytes);
        let fixed = seal(body);
        assert_eq!(actual, fixed);
        assert_eq!(decode(&fixed).unwrap().0, row);
    }
}

#[test]
fn inventory_requires_a_directory_barrier() {
    use crate::files::tests::SYNCS;
    let dir = Scratch::new();
    let files = Files::open(&dir.0).unwrap();
    let owner = files.claim_commands(REPO).unwrap();
    let (row, request) = sample(1, REPO, create(NodeKind::Dir));
    owner.give(&row, &request).unwrap();
    SYNCS.take();
    assert_eq!(owner.list().unwrap().entries, [row]);
    let log = SYNCS.take();
    assert_eq!(log.len(), 1);
    assert!(log[0].is_dir());
}
