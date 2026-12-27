//! The bounds a stream's splitting rests on, measured from the encoder, and
//! the host's answer to its own defect.
use super::*;
use crate::{
    device::{DeviceKey, KeyStore},
    host::{ReadLimits, log::Log, test_grant as grant},
};
use deve_core::TextRun;
use deve_core::{Node, TreeChange as Placed};
use deve_ledger::{
    Descriptor,
    store::{Options, Store, codec},
};
use deve_model::request::{Command, CommandBase, CommandV1, RequestForm, RequestV1};
use deve_model::{ActorId, IntentId, NodeId, NodeKind};
use std::io::{Read, Seek};

mod cost;

const WIDEST: u32 = u32::MAX;
const ID: [u8; 32] = [0xff; 32];

fn len(push: &Push<'_>) -> usize {
    Outgoing::Push(push).encoded_len()
}

/// 255 bytes, each of which JSON writes as six.
fn name() -> Cow<'static, str> {
    Cow::Owned("\u{1}".repeat(255))
}

fn version() -> wire::Version {
    wire::Version {
        count: 64,
        fingerprint: ID,
        frontier_ref: [0xff; 16],
        heads: Some((0..64).map(|i| OpId([i; 32])).collect()),
    }
}

#[test]
fn every_widest_push_fits_the_smallest_window() {
    let cursor = Binding {
        instance_hash: ID,
        repo: RepoId(ID),
        generation: [0xff; 16],
    }
    .cursor(
        BranchId([0xff; 16]),
        StreamScope::Doc(NodeId(ID)),
        DeliveryPosition {
            generation: [0xff; 16],
            number: u64::MAX,
            fingerprint: ID,
        },
        ID,
    );
    let place = Placement {
        parent: NodeId(ID),
        name: name(),
    };
    let pushes = [
        Push::SnapshotBegin(SnapshotBegin {
            subscription: WIDEST,
            message: u64::MAX,
            version: version(),
        }),
        Push::CommitEnd(CommitEnd {
            subscription: WIDEST,
            message: u64::MAX,
            parts: WIDEST,
            cursor: cursor.clone(),
            version: version(),
        }),
        Push::SnapshotEnd(SnapshotEnd {
            subscription: WIDEST,
            message: u64::MAX,
            parts: WIDEST,
            bytes: u64::MAX,
            cursor,
            fingerprint: ID,
        }),
        Push::StreamPart(StreamPart {
            subscription: WIDEST,
            message: u64::MAX,
            part: WIDEST,
            content: ChangeContent::Tree(vec![TreeChange {
                id: NodeId(ID),
                kind: NodeKind::Dir,
                before: Some(place.clone()),
                after: Some(place),
            }]),
        }),
        Push::SnapshotPart(SnapshotPart {
            subscription: WIDEST,
            message: u64::MAX,
            part: WIDEST,
            content: SnapshotContent::Tree(vec![wire::Node {
                id: NodeId(ID),
                parent: NodeId(ID),
                name: name(),
                kind: NodeKind::Dir,
            }]),
        }),
    ];
    for push in &pushes {
        let bytes = len(push);
        // A snapshot's first part leaves the begin's share of the window.
        let most = match push {
            Push::SnapshotBegin(_) => BEGIN_ROOM,
            Push::SnapshotPart(_) => MIN_WINDOW_BYTES as usize - BEGIN_ROOM,
            _ => MIN_WINDOW_BYTES as usize,
        };
        assert!(bytes <= most, "{} takes {bytes}", push.name());
    }
    // And the bound is not vacuous: two escaped names alone pass 3,000 bytes.
    assert!(len(&pushes[3]) > 3000);
}

fn pull(message: u64, room: usize) -> Pull {
    Pull {
        subscription: WIDEST,
        branch: BranchId([0; 16]),
        scope: StreamScope::Doc(NodeId(ID)),
        cursor: Cursor::Open,
        message,
        room,
        pushes: 1,
        bytes: room,
    }
}

/// Fill parts from `text` the way core offers an insert: in pieces, each a run
/// that goes on where the last stopped.
fn split(text: &str, room: usize) -> Vec<Push<'static>> {
    let chars: Vec<char> = text.chars().collect();
    let mut parts = Vec::new();
    let mut taken = 0;
    while taken < chars.len() {
        let number = parts.len() as u32;
        let mut part = Part::new(&pull(u64::MAX, room), number);
        while taken < chars.len() {
            let piece: String = chars[taken..].iter().take(4096).collect();
            let scalars = piece.chars().count() as u32;
            let run = TextRun {
                op: OpId(ID),
                offset: taken as u32,
                len: scalars,
                author: ActorId(ID),
            };
            let change = StreamChange::Insert {
                pos: taken as u32,
                run,
                text: &piece,
            };
            match part.take(change) {
                Taken::All => taken += scalars as usize,
                Taken::Scalars(n) => {
                    taken += n as usize;
                    break;
                }
                Taken::Nothing => break,
            }
        }
        parts.push(
            part.finish()
                .unwrap_or_else(|| panic!("nothing fits {room}")),
        );
    }
    parts
}

fn changes<'a>(push: &'a Push<'_>) -> &'a [TextChange<'a>] {
    match push {
        Push::StreamPart(StreamPart {
            content: ChangeContent::Text(changes),
            ..
        }) => changes,
        _ => panic!("{push:?}"),
    }
}

#[test]
fn a_long_insert_goes_as_one_run_a_part_and_three_parts_at_a_message() {
    let text = "\0".repeat(1_048_000);
    let room = 2 << 20;
    let parts = split(&text, room);
    assert_eq!(parts.len(), 3);
    let mut offset = 0;
    for part in &parts {
        assert!(len(part) <= room);
        let [TextChange::Insert(insert)] = changes(part) else {
            panic!("one run a part")
        };
        assert_eq!((insert.offset, insert.pos), (offset, offset));
        assert_eq!(insert.len as usize, insert.text.len());
        offset += insert.len;
    }
    assert_eq!(offset, 1_048_000);
    // A part is full but for less than a piece of the widest scalar and the
    // digits of its length.
    assert!(parts[0..2].iter().all(|p| room - len(p) < 16));
}

#[test]
fn every_room_from_one_scalar_up_is_filled_and_never_passed() {
    let text = "a\u{1}é\u{10000}\"\\".repeat(2000);
    let one = {
        let mut part = Part::new(&pull(u64::MAX, usize::MAX), 0);
        let change = StreamChange::Insert {
            pos: 0,
            run: TextRun {
                op: OpId(ID),
                offset: 0,
                len: 1,
                author: ActorId(ID),
            },
            text: "\u{1}",
        };
        assert_eq!(part.take(change), Taken::All);
        len(&part.finish().expect("one scalar"))
    };
    // `one` has one-digit positions, length and part. A later piece is measured
    // with up to sixteen bytes more.
    for room in [one + 16, one + 17, one + 23, 1000, 4096, 10_000] {
        let parts = split(&text, room);
        let joined: String = parts
            .iter()
            .flat_map(|p| changes(p))
            .map(|c| match c {
                TextChange::Insert(i) => i.text.to_string(),
                TextChange::Delete(_) => unreachable!(),
            })
            .collect();
        assert_eq!(joined, text, "room {room}");
        assert!(parts.iter().all(|p| len(p) <= room), "room {room}");
    }
}

#[test]
fn a_change_that_does_not_fit_is_left_whole_for_the_next_part() {
    let delete = |part: &mut Part| part.take(StreamChange::Delete { pos: 0, len: 1 });
    let mut part = Part::new(&pull(1, usize::MAX), 0);
    assert_eq!(delete(&mut part), Taken::All);
    let two = {
        assert_eq!(delete(&mut part), Taken::All);
        len(&part.finish().expect("two deletions"))
    };
    for (room, fit) in [(two - 1, 1), (two, 2)] {
        let mut part = Part::new(&pull(1, room), 0);
        let taken = (0..2).filter(|_| delete(&mut part) == Taken::All).count();
        assert_eq!(taken, fit);
        assert_eq!(changes(&part.finish().expect("a deletion")).len(), fit);
    }
}

#[test]
fn a_fresh_part_at_the_smallest_window_takes_every_kind_of_change() {
    let widest = |scope| Pull {
        subscription: WIDEST,
        branch: BranchId([0xff; 16]),
        scope,
        cursor: Cursor::Open,
        message: u64::MAX,
        room: MIN_WINDOW_BYTES as usize,
        pushes: 1,
        bytes: MIN_WINDOW_BYTES as usize,
    };
    let node = Node {
        id: NodeId(ID),
        parent: NodeId(ID),
        name: name().into_owned(),
        kind: NodeKind::Dir,
    };
    let change = Placed {
        id: NodeId(ID),
        before: Some(node.clone()),
        after: Some(node),
    };
    let mut tree = Part::new(&widest(StreamScope::Tree), WIDEST);
    assert_eq!(tree.take(StreamChange::Tree(&change)), Taken::All);
    let doc = widest(StreamScope::Doc(NodeId(ID)));
    let delete = StreamChange::Delete {
        pos: u32::MAX,
        len: u32::MAX,
    };
    assert_eq!(Part::new(&doc, WIDEST).take(delete), Taken::All);
    let text = "\u{1}".repeat(4096);
    let insert = StreamChange::Insert {
        pos: u32::MAX,
        run: TextRun {
            op: OpId(ID),
            offset: u32::MAX,
            len: u32::MAX,
            author: ActorId(ID),
        },
        text: &text,
    };
    let taken = Part::new(&doc, WIDEST).take(insert);
    assert!(matches!(taken, Taken::Scalars(n) if n > 1000), "{taken:?}");
}

// Each grant changes nothing in the tree, so each gives just one commit.end.
fn grants(count: u8) -> (tempfile::TempDir, RepoId, DeliveryPosition, Engine) {
    let dir = tempfile::tempdir().unwrap();
    let keys = dir.path().join("keys");
    let host = DeviceKey::open_or_create(&keys).unwrap().public_key();
    let descriptor = Descriptor {
        root_key: deve_ledger::public_key(&[9; 32]),
        nonce: [2; 16],
    };
    let repo = deve_ledger::repo_id(&descriptor.root_key, &descriptor.nonce);
    let clock = &|| Some(1);
    Store::create(dir.path(), &descriptor, repo, Options::default(), clock)
        .unwrap()
        .close()
        .unwrap();
    let store = || Store::open(dir.path(), repo, Options::default(), clock).unwrap();
    let engine = |store| {
        let key = Box::new(DeviceKey::open(&keys).unwrap());
        Engine::new(store, dir.path(), 0, key, Box::new(|| Some(1))).unwrap()
    };
    let first = engine(store());
    let before = first.delivery_position();
    first.close().unwrap();
    let mut writing = store();
    let mut frontier = Frontier::root();
    for seq in 1..=count {
        let op = grant::grant_op(repo, host, seq, frontier);
        frontier = Frontier::from([deve_ledger::op_id(&deve_ledger::encode(&op))]);
        let frame = grant::signed(&op);
        let frames = [frame.as_slice()];
        let key = codec::RequestKey {
            creating_key: host,
            request_id: [seq; 16],
        };
        let digest = RequestV1::signed_entry(repo, &frames).unwrap().digest();
        writing
            .settle_entry(key, repo, digest, &frames, clock)
            .unwrap();
    }
    writing.close().unwrap();
    let engine = engine(store());
    (dir, repo, before, engine)
}

#[test]
fn a_run_stops_at_the_bound_of_its_pull() {
    let (_dir, repo, before, mut engine) = grants(6);
    let mut reads = Reads::new(ReadLimits::default()).unwrap();
    let binding = Binding {
        instance_hash: ID,
        repo,
        generation: before.generation,
    };
    let mut streams = Streams {
        engine: &mut engine,
        reads: &mut reads,
        binding: &binding,
        snapshot_bytes: 32 << 20,
        units: 100,
        log: None,
    };
    // The lengths of a run's pushes, from the push numbered `message`, and the
    // number and the commit of each.
    let mut run = |message, pushes, bytes| {
        let pull = Pull {
            subscription: 1,
            branch: BranchId::MAIN,
            scope: StreamScope::Tree,
            cursor: Cursor::Live {
                at: position(before),
                change: 0,
                scalars: 0,
                part: 0,
                staged: 0,
            },
            message,
            room: 1 << 20,
            pushes,
            bytes,
        };
        let pages = streams.run(&pull).unwrap();
        let pushes = pages.iter().filter_map(|page| match page {
            Page::Push { text, installs, .. } => {
                let push: serde_json::Value = serde_json::from_str(text).unwrap();
                let number = push["params"]["message"].as_str().unwrap().to_owned();
                Some((text.len(), number, *installs))
            }
            _ => None,
        });
        pushes.collect::<Vec<_>>()
    };
    // Six commits one after another, each with its own number.
    let numbered: Vec<_> = run(1, 16, 1 << 20)
        .into_iter()
        .map(|(_, number, installs)| (number, installs))
        .collect();
    let expected: Vec<_> = (1..=6)
        .map(|n: u64| (n.to_string(), Some(before.number + n)))
        .collect();
    assert_eq!(numbered, expected);
    let mut run = |message, pushes, bytes| -> Vec<usize> {
        let pushed = run(message, pushes, bytes).into_iter();
        pushed.map(|(len, ..)| len).collect()
    };
    let one = run(1, 1, 1)[0];
    assert_eq!(run(1, 16, 1 << 20), [one; 6]);
    assert_eq!(run(1, 4, 1 << 20), [one; 4]);
    assert_eq!(run(1, 16, 3 * one), [one; 3]);
    assert_eq!(run(1, 16, 3 * one - 1), [one; 2]);
    assert_eq!(run(1, 16, 1), [one]);
    // The push numbered 10 is one byte longer than the one numbered 9. A page
    // that passes the bound is handed on, for the session to learn its length.
    let nine = run(9, 1, 1)[0];
    assert_eq!(run(9, 16, 2 * nine), [nine, nine + 1]);
}

#[test]
fn an_offset_core_did_not_give_resets_one_stream_and_logs_it() {
    let dir = tempfile::tempdir().unwrap();
    let keys = dir.path().join("keys");
    let host = DeviceKey::open_or_create(&keys).unwrap().public_key();
    let descriptor = Descriptor {
        root_key: deve_ledger::public_key(&[9; 32]),
        nonce: [2; 16],
    };
    let repo = deve_ledger::repo_id(&descriptor.root_key, &descriptor.nonce);
    let clock = &|| Some(1);
    Store::create(dir.path(), &descriptor, repo, Options::default(), clock)
        .unwrap()
        .close()
        .unwrap();
    let store = || Store::open(dir.path(), repo, Options::default(), clock).unwrap();
    let engine = |store| {
        let key = Box::new(DeviceKey::open(&keys).unwrap());
        Engine::new(store, dir.path(), 0, key, Box::new(|| Some(1))).unwrap()
    };
    let first = engine(store());
    let before = first.delivery_position();
    first.close().unwrap();
    // One commit after it, which changes nothing in the tree.
    let mut writing = store();
    let frame = grant::grant(repo, host, 1, Frontier::root());
    let frames = [frame.as_slice()];
    let key = codec::RequestKey {
        creating_key: host,
        request_id: [1; 16],
    };
    let digest = RequestV1::signed_entry(repo, &frames).unwrap().digest();
    writing
        .settle_entry(key, repo, digest, &frames, clock)
        .unwrap();
    writing.close().unwrap();
    let mut engine = engine(store());
    let mut reads = Reads::new(ReadLimits::default()).unwrap();
    let binding = Binding {
        instance_hash: ID,
        repo,
        generation: before.generation,
    };
    let (log, mut lines) = Log::scratch();
    let mut streams = Streams {
        engine: &mut engine,
        reads: &mut reads,
        binding: &binding,
        snapshot_bytes: 32 << 20,
        units: 100,
        log: Some(&log),
    };
    let live = |change| Pull {
        subscription: 1,
        branch: BranchId::MAIN,
        scope: StreamScope::Tree,
        cursor: Cursor::Live {
            at: position(before),
            change,
            scalars: 0,
            part: 0,
            staged: 0,
        },
        message: 1,
        room: 1 << 20,
        pushes: 1,
        bytes: 1 << 20,
    };
    let reset = streams.page(&live(7)).unwrap();
    let evicted = ErrorCode::CursorInvalidEvicted;
    assert!(matches!(reset, Page::Reset { code, limit: None } if code == evicted));
    // The next pull, of any stream, is served.
    let served = streams.page(&live(0)).unwrap();
    assert!(matches!(served, Page::Push { .. }));
    let mut written = String::new();
    lines.rewind().unwrap();
    lines.read_to_string(&mut written).unwrap();
    assert!(
        written.contains("stream_defect an offset core did not give"),
        "{written}"
    );
}

fn granted_engine(dir: &tempfile::TempDir, cache: u64) -> (Engine, RepoId, deve_core::Session) {
    let keys = dir.path().join("keys");
    let host = DeviceKey::open_or_create(&keys).unwrap().public_key();
    let descriptor = Descriptor {
        root_key: deve_ledger::public_key(&[9; 32]),
        nonce: [2; 16],
    };
    let repo = deve_ledger::repo_id(&descriptor.root_key, &descriptor.nonce);
    let clock = &|| Some(1);
    Store::create(dir.path(), &descriptor, repo, Options::default(), clock)
        .unwrap()
        .close()
        .unwrap();
    let mut writing = Store::open(dir.path(), repo, Options::default(), clock).unwrap();
    let frame = grant::grant(repo, host, 1, Frontier::root());
    let frames = [frame.as_slice()];
    let key = codec::RequestKey {
        creating_key: host,
        request_id: [1; 16],
    };
    let digest = RequestV1::signed_entry(repo, &frames).unwrap().digest();
    writing
        .settle_entry(key, repo, digest, &frames, clock)
        .unwrap();
    writing.close().unwrap();
    let store = Store::open(dir.path(), repo, Options::default(), clock).unwrap();
    let device = Box::new(DeviceKey::open(&keys).unwrap());
    let engine = Engine::new(store, dir.path(), cache, device, Box::new(|| Some(1))).unwrap();
    let session = engine.open_session(host).unwrap();
    (engine, repo, session)
}

fn create_doc(engine: &mut Engine, repo: RepoId, session: &deve_core::Session, n: u8, name: &str) {
    let create = Command::DocCreate {
        parent: NodeId::ROOT,
        name,
        base: CommandBase {
            branch: BranchId::MAIN,
            intent: IntentId([n; 16]),
            base: Frontier::root(),
        },
    };
    let command = CommandV1::new(grant::AUTHOR, create).unwrap();
    let form = RequestForm::Command(command);
    let request = RequestV1 { repo, form };
    engine.command(session, [n; 16], &request).unwrap();
}

/// Width alone can force retries even with a full message of credit.
/// Count actual encoded bytes, including the envelope and JSON escapes.
#[test]
fn tree_snapshot_units_against_a_message() {
    let units = ReadLimits::default().units.view;
    let room = MESSAGE_BYTES - BEGIN_ROOM;
    #[cfg(target_pointer_width = "64")]
    assert_eq!((size_of::<Node>(), size_of::<wire::Node<'_>>()), (96, 96));
    assert_eq!(deve_model::request::MAX_NAME_LEN, 255);
    assert_eq!(name().len(), deve_model::request::MAX_NAME_LEN);
    // First attempt and first fitting part, including the whole envelope.
    for (name, fits, first, sent) in [
        ("x".to_string(), 8192, 2_850_958, 1_425_550),
        ("x".repeat(255), 4096, 7_012_494, 1_753_230),
        (name().into_owned(), 1024, 27_902_094, 1_744_014),
    ] {
        let mut count = units;
        let mut built = 0;
        loop {
            let nodes = (0..count)
                .map(|i| Node {
                    id: NodeId(OpId::from_u64(i as u64 + 1).0),
                    parent: NodeId::ROOT,
                    name: name.clone(),
                    kind: NodeKind::Doc,
                })
                .collect();
            built += count;
            let part = SnapshotPart {
                subscription: WIDEST,
                message: u64::MAX,
                part: 0,
                content: snapshot_content(WidePart::Tree(nodes)).unwrap(),
            };
            let push = Push::SnapshotPart(part);
            let bytes = len(&push);
            if count == units {
                assert_eq!(bytes, first);
            }
            if bytes <= room {
                assert_eq!(count, fits);
                assert_eq!(built, 2 * units - fits);
                assert_eq!(bytes, sent);
                let Push::SnapshotPart(mut full) = push else {
                    unreachable!()
                };
                full.part = u32::MAX;
                let later = len(&Push::SnapshotPart(full));
                assert_eq!(later, sent + 9);
                assert!(later <= MESSAGE_BYTES);
                break;
            }
            assert!(count > 1);
            count /= 2;
        }
    }
}

/// Force the same halving path on a small real tree with the least
/// configurable window. A later commit makes the snapshot historical.
#[test]
fn tree_snapshot_retries_count_visits_and_replays() {
    for (cache, expected_loads) in [(0, [11, 11]), (80 << 20, [1, 0])] {
        let dir = tempfile::tempdir().unwrap();
        let (mut engine, repo, session) = granted_engine(&dir, cache);
        for n in 2..34 {
            create_doc(&mut engine, repo, &session, n, &format!("{n:0255}"));
        }
        let (at, version) = engine.stream_open(BranchId::MAIN, Scope::Tree).unwrap();
        create_doc(&mut engine, repo, &session, 34, "later");
        let limits = ReadLimits::default();
        let mut reads = Reads::new(limits).unwrap();
        let binding = Binding {
            instance_hash: ID,
            repo,
            generation: at.generation,
        };
        let mut streams = Streams {
            engine: &mut engine,
            reads: &mut reads,
            binding: &binding,
            snapshot_bytes: 32 << 20,
            units: limits.units.view,
            log: None,
        };
        let pull = Pull {
            branch: BranchId::MAIN,
            scope: StreamScope::Tree,
            ..pull(2, MIN_WINDOW_BYTES as usize)
        };
        streams.engine.test_take_tree_entries();
        streams.engine.take_view_work();
        for expected in expected_loads {
            let Ok(Some((Push::SnapshotPart(part), SnapshotNext::Tree(next)))) =
                streams.content(&pull, 2, 0, &version, SnapshotNext::Start)
            else {
                panic!("expected a tree part")
            };
            let SnapshotContent::Tree(nodes) = part.content else {
                panic!("expected nodes")
            };
            let visits = streams.engine.test_take_tree_entries();
            let loads = streams.engine.take_view_work().loads;
            eprintln!(
                "cache={cache} part={} visits={visits} loads={loads}",
                nodes.len()
            );
            assert_eq!(nodes.len(), 16);
            // 16,384 down to 32: ten attempts build the whole tree.
            // The last builds 16 nodes and looks ahead by one ID.
            assert_eq!(visits, 10 * 32 + 16 + 1);
            assert_eq!(loads, expected);

            // Continue at the lookahead node. The second part has the whole
            // window. The later creation must never enter the old snapshot.
            let Ok(Some((Push::SnapshotPart(tail), SnapshotNext::End))) =
                streams.content(&pull, 3, 1, &version, SnapshotNext::Tree(next))
            else {
                panic!("expected the final tree part")
            };
            assert_eq!((tail.part, tail.message), (1, 3));
            let SnapshotContent::Tree(rest) = tail.content else {
                panic!("expected nodes")
            };
            assert_eq!(rest.len(), 16);
            assert_eq!(rest[0].id, next);
            assert_eq!(streams.engine.test_take_tree_entries(), 16);
            assert_eq!(streams.engine.take_view_work().loads, u64::from(cache == 0));
            let mut names: Vec<_> = nodes
                .iter()
                .chain(&rest)
                .map(|row| row.name.as_ref())
                .collect();
            names.sort_unstable();
            for (name, n) in names.into_iter().zip(2..34) {
                assert_eq!(name, format!("{n:0255}"));
            }
        }
    }
}

/// Two streams of the tree at one position. The first goes two commits ahead
/// before the second asks for its first `commit.end`, whose version the kept
/// step holds: no delivery rows are scanned for it.
#[test]
fn an_overtaken_stream_scans_no_delivery_rows_for_its_commit_end() {
    let dir = tempfile::tempdir().unwrap();
    let (mut engine, repo, session) = granted_engine(&dir, 8 << 20);
    let before = engine.delivery_position();
    for (n, name) in [(2_u8, "one"), (3, "two")] {
        create_doc(&mut engine, repo, &session, n, name);
    }
    assert_eq!(engine.delivery_position().number, before.number + 2);
    let mut reads = Reads::new(ReadLimits::default()).unwrap();
    let binding = Binding {
        instance_hash: ID,
        repo,
        generation: before.generation,
    };
    let start = Cursor::Live {
        at: position(before),
        change: 0,
        scalars: 0,
        part: 0,
        staged: 0,
    };
    // One page of a follower at `cursor`: its push and where it goes on.
    let page = |engine: &mut Engine, reads: &mut Reads, cursor| {
        let mut streams = Streams {
            engine,
            reads,
            binding: &binding,
            snapshot_bytes: 32 << 20,
            units: 100,
            log: None,
        };
        let pull = Pull {
            subscription: 1,
            branch: BranchId::MAIN,
            scope: StreamScope::Tree,
            cursor,
            message: 1,
            room: 1 << 20,
            pushes: 1,
            bytes: 1 << 20,
        };
        match streams.page(&pull).unwrap() {
            Page::Push { text, next, .. } => (text, next),
            other => panic!("{other:?}"),
        }
    };
    let (part, end) = page(&mut engine, &mut reads, start);
    assert!(matches!(end, Cursor::CommitEnd { .. }), "{end:?}");
    engine.take_view_work();
    let (first_end, second) = page(&mut engine, &mut reads, end);
    let (_, ahead) = page(&mut engine, &mut reads, second);
    page(&mut engine, &mut reads, ahead);
    // The second follower, from the same start.
    let (same, end) = page(&mut engine, &mut reads, start);
    assert_eq!(same, part);
    assert_eq!(page(&mut engine, &mut reads, end).0, first_end);
    assert_eq!(engine.take_view_work().scans, 0);
}
