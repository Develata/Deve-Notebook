//! The bounds a stream's splitting rests on, measured from the encoder.
use super::*;
use deve_core::TextRun;
use deve_model::{ActorId, NodeId, NodeKind};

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
        assert!(
            bytes <= MIN_WINDOW_BYTES as usize,
            "{} takes {bytes}",
            push.name()
        );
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
