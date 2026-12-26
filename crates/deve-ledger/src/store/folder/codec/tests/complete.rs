//! Non-degenerate, independently spelled schema 1 examples. Do not use
//! the production field writer to assemble the expected byte strings.
use super::*;

fn pin<R: Row + Eq + std::fmt::Debug>(key: R::Key, row: R, k: &str, value: &str) {
    let k = bytes(k);
    let v = bytes(value);
    assert_eq!(R::key(key), k);
    let encoded = row.encode(key).unwrap();
    assert_eq!(encoded.len(), v.len(), "{}", R::TABLE);
    assert_eq!(
        encoded.iter().zip(&v).position(|(a, b)| a != b),
        None,
        "{}",
        R::TABLE
    );
    assert_eq!(R::decode(R::parse(&k).unwrap(), &v).unwrap(), row);
}

fn tag<T: Field + Eq + std::fmt::Debug>(tag: u8, value: T) {
    let mut out = bytes::writer(2);
    value.put(&mut out);
    assert_eq!(out.finish(), [1, tag]);
    let data = [1, tag];
    let mut input = Reader::versioned(&data).unwrap();
    assert_eq!(T::get(&mut input).unwrap(), value);
    input.finish().unwrap();
}

#[test]
fn halt_codes_in_both_directions() {
    tag(0, None::<Halt>);
    tag(1, Some(Halt::Folder));
    tag(2, Some(Halt::ManyMissing));
    tag(3, Some(Halt::ManyNames));
    tag(4, Some(Halt::Restored));
    tag(5, Some(Halt::Occupied));
}

#[test]
fn remaining_codes_in_both_directions() {
    tag(0, Answer::None);
    tag(1, Answer::Files);
    tag(2, Answer::Notebook);
    tag(1, Strategy::Exchange);
    tag(2, Strategy::TwoRenames);
    tag(3, Strategy::ReplaceFile);
    tag(1, PauseCode::NotUtf8);
    tag(2, PauseCode::FileTooLarge);
    tag(3, PauseCode::KeptFull);
    tag(4, PauseCode::TooManyChanges);
    tag(5, PauseCode::BaseNotRepresentable);
    tag(6, PauseCode::CapacityExceeded);
    tag(1, Kind::Kept);
    tag(2, Kind::TakenBack);
    tag(3, Kind::SavedOver);
    tag(4, Kind::Overlap);
    tag(5, Kind::OtherFile);
    tag(1, Reason::NoSingleBase);
    tag(2, Reason::Conflict);
    tag(3, Reason::AmbiguousSlide);
    tag(4, Reason::StandsTwice);
    tag(5, Reason::OldVersionUnknown);
    tag(6, Reason::CutShort);
    tag(7, Reason::TooMuchWork);
    tag(8, Reason::Restored);
}

#[test]
fn folder_vector() {
    let id = [0x11; 16];

    let file = FileId {
        inode: 3,
        birth: Some(Time {
            seconds: -2,
            nanos: 4,
        }),
    };
    let ino = "0000000000000003 01 fffffffffffffffe 00000004";
    let author = ActorId([0x43; 32]);
    pin(
        id,
        Folder {
            attached: true,
            path: b"/z".to_vec(),
            root: file,
            strategy: Strategy::TwoRenames,
            can_ask: true,
            identity: false,
            author,
            halt: Some(Halt::ManyNames),
            answer: Answer::Notebook,
            run: [0x51; 16],
            next: Some([0x61; 16]),
        },
        "11*16",
        &format!("01 01 00000002 2f7a {ino} 02 01 00 43*32 03 02 51*16 01 61*16"),
    );
}

#[test]
fn all_remaining_tables_and_publish_variants() {
    let id = [0x11; 16];
    let doc = NodeId([0x22; 32]);
    let key = "11*16 22*32";
    let file = FileId {
        inode: 3,
        birth: Some(Time {
            seconds: -2,
            nanos: 4,
        }),
    };
    let ino = "0000000000000003 01 fffffffffffffffe 00000004";
    let author = ActorId([0x43; 32]);
    let to = Destination {
        at: Place {
            parent: NodeId([0x31; 32]),
            name: "x".into(),
        },
        chosen_for: Place {
            parent: NodeId([0x32; 32]),
            name: "yz".into(),
        },
    };
    let at = "31*32 00000001 78";
    let chosen = "32*32 00000002 797a";
    let version = Version {
        heads: Frontier::from([OpId([0x72; 32]), OpId([0x71; 32])]),
        text: Fingerprint {
            hash: [0x73; 32],
            len: 5,
        },
    };
    let written = "0000000000000002 71*32 72*32 73*32 0000000000000005";
    pin(
        (id, doc),
        Publish::Write {
            to: to.clone(),
            stage: [0x81; 16],
            old: Some([0x82; 16]),
            file,
            version: version.clone(),
        },
        key,
        &format!("01 01 {at} {chosen} 81*16 01 82*16 {ino} {written}"),
    );

    let mut sequence = format!("01 {written} 00 0100");
    let mut visits = Vec::new();
    for n in 0..=255u8 {
        visits.push(Visit {
            version: Version {
                heads: Frontier::from([OpId([n; 32])]),
                text: Fingerprint {
                    hash: [255 - n; 32],
                    len: u64::from(n),
                },
            },
            save: n % 2 == 1,
        });
        sequence.push_str(&format!(
            " 0000000000000001 {n:02x}*32 {:02x}*32 {n:016x} 0{}",
            255 - n,
            n % 2
        ));
    }
    let history = History {
        witness: Some(Visit {
            version: version.clone(),
            save: false,
        }),
        visits,
    };
    let observed = Fingerprint {
        hash: [0x41; 32],
        len: 6,
    };
    let copied = Fingerprint {
        hash: [0x42; 32],
        len: 7,
    };
    let record = Record {
        at: to.at,
        chosen_for: Some(to.chosen_for),
        file,
        gone: true,
        missing: Some(8),
        present: Some(9),
        trashed: Some(10),
        answer: Answer::Files,
        doc: Some(Box::new(Document {
            history: history.clone(),
            observed,
            read: Some(Attributes {
                size: 11,
                modified: Time {
                    seconds: 12,
                    nanos: 13,
                },
                changed: Time {
                    seconds: 14,
                    nanos: 15,
                },
            }),
            pause: Some(Pause {
                code: PauseCode::KeptFull,
                old: true,
                copied: Some(copied),
                since: Some(16),
            }),
            published: Some(17),
        })),
    };
    let raw = format!(
        "01 {at} 01 {chosen} {ino} 01 01 0000000000000008 01 0000000000000009 01 000000000000000a 01 01 {sequence} 41*32 0000000000000006 01 000000000000000b 000000000000000c 0000000d 000000000000000e 0000000f 01 03 01 01 42*32 0000000000000007 01 0000000000000010 01 0000000000000011"
    );
    // All optional fields, two names, 257 visits, 258 heads.
    assert_eq!(bytes(&raw).len(), 12_856 + 3 + 258 * 32);
    pin((id, doc), record, key, &raw);
    pin(
        (id, [0x91; 16]),
        Old {
            doc,
            history,
            expected: observed,
            also: Some(copied),
            since: Some(18),
        },
        "11*16 91*16",
        &format!(
            "01 22*32 {sequence} 41*32 0000000000000006 01 42*32 0000000000000007 01 0000000000000012"
        ),
    );
    pin(
        BranchId([0xa1; 16]),
        Candidate {
            doc,
            base: Frontier::from([OpId([0xa2; 32])]),
            version,
            reason: Reason::Restored,
            time: Some(19),
        },
        "a1*16",
        &format!("01 22*32 0000000000000001 a2*32 {written} 08 01 0000000000000013"),
    );
    pin(
        (doc, 20),
        Mark {
            kind: Kind::Overlap,
            intent: Some(IntentKey {
                author,
                intent: IntentId([0xb1; 16]),
            }),
            heads: Frontier::from([OpId([0xb2; 32])]),
            range: 21..22,
        },
        "22*32 0000000000000014",
        "01 04 01 43*32 b1*16 0000000000000001 b2*32 0000000000000015 0000000000000016",
    );

    let k = "22*32 ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    let key = (doc, Fingerprint::of(b"abc").hash);
    pin(key, Length(3), k, "01 00000003");
    pin(key, Kept(b"abc".to_vec()), k, "01 00000003 616263");
}

#[test]
fn publish_without_a_stage() {
    let key = "11*16 22*32";
    let k = ([0x11; 16], NodeId([0x22; 32]));
    let to = Destination {
        at: Place {
            parent: NodeId([0x31; 32]),
            name: "x".into(),
        },
        chosen_for: Place {
            parent: NodeId([0x32; 32]),
            name: "yz".into(),
        },
    };
    pin(
        k,
        Publish::Rename {
            to,
            via: Some([0x83; 16]),
        },
        key,
        "01 02 31*32 00000001 78 32*32 00000002 797a 01 83*16",
    );
    pin(k, Publish::Remove([0x84; 16]), key, "01 03 84*16");
    pin(k, Publish::RemoveDir, key, "01 04");
}
