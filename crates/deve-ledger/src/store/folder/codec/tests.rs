mod complete;
use super::*;
use proptest::prelude::{any, prop, prop_assert_eq, proptest};

fn bytes(raw: &str) -> Vec<u8> {
    let mut result = Vec::new();
    for word in raw.split_ascii_whitespace() {
        let (hex, n) = word
            .split_once('*')
            .map_or((word, 1), |(h, n)| (h, n.parse().unwrap()));
        assert!(hex.len().is_multiple_of(2));
        for _ in 0..n {
            for i in (0..hex.len()).step_by(2) {
                result.push(u8::from_str_radix(&hex[i..i + 2], 16).unwrap());
            }
        }
    }
    result
}

fn vector(name: &str) -> (Vec<u8>, Vec<u8>) {
    let spec = include_str!("../../../../../../docs/work/3-publish.md");
    let line = spec
        .lines()
        .find(|l| l.starts_with(&format!("{name} ")))
        .unwrap();
    let (k, v) = line.split_once(" = ").unwrap();
    let k = bytes(k.split_once(' ').unwrap().1);
    (k, bytes(v))
}

fn example<R: Row + std::fmt::Debug + Eq>(key: R::Key, row: R) {
    let (k, v) = vector(R::TABLE);
    assert_eq!(R::key(key), k, "{} key", R::TABLE);
    assert_eq!(row.encode(key).unwrap(), v, "{} value", R::TABLE);
    assert_eq!(R::decode(R::parse(&k).unwrap(), &v).unwrap(), row);
    for n in 0..k.len() {
        assert!(validate(R::TABLE, &k[..n], &v).is_err())
    }
    for n in 0..v.len() {
        assert!(validate(R::TABLE, &k, &v[..n]).is_err())
    }
    for raw in [[&[2][..], &v[1..]].concat(), [v.as_slice(), &[0]].concat()] {
        assert!(validate(R::TABLE, &k, &raw).is_err())
    }
}

#[test]
fn eight_worked_examples() {
    let id = [0xa1; 16];
    let doc = NodeId([0xd4; 32]);
    let file = |inode| FileId { inode, birth: None };
    let at = Place {
        parent: NodeId::ROOT,
        name: "x.md".into(),
    };
    let text = Fingerprint::of(b"");
    let version = Version {
        heads: Frontier::root(),
        text,
    };
    let history = History {
        witness: None,
        visits: vec![Visit {
            version: version.clone(),
            save: false,
        }],
    };
    assert_eq!(TABLES.len(), 8);
    example(
        id,
        Folder {
            attached: true,
            path: b"/x".to_vec(),
            root: file(7),
            strategy: Strategy::Exchange,
            can_ask: true,
            identity: true,
            author: ActorId([0xb2; 32]),
            halt: None,
            answer: Answer::None,
            run: [0xc3; 16],
            next: None,
        },
    );
    example(
        (id, doc),
        Record {
            at: at.clone(),
            chosen_for: None,
            file: file(8),
            gone: false,
            missing: None,
            present: None,
            trashed: None,
            answer: Answer::None,
            doc: Some(Box::new(Document {
                history: history.clone(),
                observed: text,
                read: None,
                pause: None,
                published: None,
            })),
        },
    );
    example(
        (id, doc),
        Publish::Write {
            to: Destination {
                at: at.clone(),
                chosen_for: at,
            },
            stage: [0xe5; 16],
            old: None,
            file: file(9),
            version,
        },
    );
    example(
        (id, [0xe5; 16]),
        Old {
            doc,
            history,
            expected: text,
            also: None,
            since: None,
        },
    );
    example(
        BranchId([0xf6; 16]),
        Candidate {
            doc,
            base: Frontier::root(),
            version: Version {
                heads: [OpId([0x17; 32])].into(),
                text: Fingerprint::of(b"a"),
            },
            reason: Reason::Conflict,
            time: None,
        },
    );
    example(
        (doc, 1),
        Mark {
            kind: Kind::OtherFile,
            intent: None,
            heads: Frontier::root(),
            range: 0..0,
        },
    );
    example((doc, Fingerprint::of(&[255]).hash), Length(1));
    example((doc, Fingerprint::of(&[255]).hash), Kept(vec![255]));
}

#[test]
fn noncanonical_fields_are_corrupt() {
    for ids in [[2, 1], [1, 1]] {
        let mut raw = 2_u64.to_be_bytes().to_vec();
        for byte in ids {
            raw.extend([byte; 32])
        }
        assert!(Frontier::get(&mut Reader::new(&raw)).is_err());
    }
    assert!(Frontier::get(&mut Reader::new(&[255; 8])).is_err());
    assert!(History::get(&mut Reader::new(&[0, 1, 1])).is_err());
    assert!(Time::get(&mut Reader::new(&[255; 12])).is_err());
    assert!(Kept::decode((NodeId::from_u64(1), [0; 32]), &[1, 0, 0, 0, 1, 255]).is_err());
    assert!(Publish::decode(([0; 16], NodeId::ROOT), &[1, 4]).is_err());
    assert!(Publish::decode(([0; 16], NodeId::from_u64(1)), &[1, 5]).is_err());
    assert!(Reason::get(&mut Reader::new(&[0])).is_err());
    assert!(PauseCode::get(&mut Reader::new(&[7])).is_err());
    assert!(Kind::get(&mut Reader::new(&[6])).is_err());
    for name in [".deve", "../escape", "a/b", "a\0b", ""] {
        let place = Place {
            parent: NodeId::ROOT,
            name: name.into(),
        };
        let rename = Publish::Rename {
            to: Destination {
                at: place.clone(),
                chosen_for: place,
            },
            via: None,
        };
        assert!(rename.encode(([0; 16], NodeId::from_u64(1))).is_err());
    }
}

proptest! {
    #[test]
    fn canonical_roundtrip(
        seconds in any::<i64>(), nanos in 0..1_000_000_000u32, since in any::<Option<u64>>(),
        ids in prop::collection::vec(any::<u64>(),0..40), count in 1..=256usize,
        token in any::<Token>(), discriminator in 0..6usize,
    ){
        let time=Time{seconds,nanos};
        let place=Place{parent:NodeId::ROOT,name:"草稿.md".into()};
        let text=Fingerprint::of(b"ABC\r\n");
        let visit=Visit{version:Version{heads:ids.into_iter().map(OpId::from_u64).collect(),text},save:true};
        let row=Record{
            at:place.clone(),chosen_for:Some(place),file:FileId{inode:9,birth:Some(time)},
            gone:true,missing:since,present:since,trashed:since,answer:Answer::Notebook,
            doc:Some(Box::new(Document{
                history:History{witness:(count==256).then(||visit.clone()),visits:vec![visit;count]},
                observed:text,read:Some(Attributes{size:text.len,modified:time,changed:time}),
                pause:Some(Pause{code:[PauseCode::NotUtf8,PauseCode::FileTooLarge,PauseCode::KeptFull,PauseCode::TooManyChanges,
                PauseCode::BaseNotRepresentable,PauseCode::CapacityExceeded][discriminator],old:true,copied:Some(text),since}),published:since,
            }))
        };
        let key=(token,NodeId::from_u64(1));
        let raw=row.encode(key).unwrap();
        let decoded=Record::decode(key,&raw).unwrap();
        prop_assert_eq!(decoded.encode(key).unwrap(),raw);
        prop_assert_eq!(row,decoded);
    }
}

#[cfg(all(unix, feature = "testkit"))]
mod recovery {
    use super::*;
    use crate::store::{Options, Store, tests::Directory};
    use std::os::unix::fs::OpenOptionsExt;

    fn create() -> (Directory, Store) {
        let dir = Directory::new();
        let descriptor = crate::Descriptor {
            root_key: crate::public_key(&[7; 32]),
            nonce: [4; 16],
        };
        let pin = crate::repo_id(&descriptor.root_key, &descriptor.nonce);
        let mut store =
            Store::create(&dir.0, &descriptor, pin, Options::default(), &|| None).unwrap();
        for &name in TABLES {
            let (k, v) = vector(name);
            store.test_edit_raw_row(name, &k, Some(&v)).unwrap();
        }
        (dir, store)
    }
    fn scratch(_: &std::path::Path) -> std::io::Result<std::fs::File> {
        let dir = Directory::new();
        let path = dir.0.join("scratch");
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        std::fs::remove_file(path)?;
        Ok(file)
    }

    #[test]
    fn check_and_rebuild_preserve_every_byte() {
        let (dir, mut store) = create();
        let pin = store.repo();
        store.rebuild_derived().unwrap();
        store.close().unwrap();
        Store::check(&dir.0, pin, scratch).unwrap();
        Store::recover_derived(&dir.0, pin, Options::default()).unwrap();
        let store = Store::open(&dir.0, pin, Options::default(), &|| None).unwrap();
        for &name in TABLES {
            assert_eq!(store.table_rows(name).unwrap(), [vector(name)], "{name}");
        }
    }

    #[test]
    fn check_reports_damage_and_newer_versions_separately() {
        for &name in TABLES {
            for newer in [false, true] {
                let (dir, mut store) = create();
                let pin = store.repo();
                let (key, mut raw) = vector(name);
                if newer {
                    raw[0] = 2
                } else {
                    raw.pop();
                }
                store.test_edit_raw_row(name, &key, Some(&raw)).unwrap();
                store.close().unwrap();
                let error = Store::check(&dir.0, pin, scratch).unwrap_err();
                assert!(
                    if newer {
                        matches!(error, StoreError::FolderVersionUnsupported(2))
                    } else {
                        matches!(error, StoreError::FolderCorrupt(_))
                    },
                    "{name}: {error}"
                );
            }
        }
    }

    #[test]
    fn a_partial_set_is_neither_an_older_store_nor_an_op_failure() {
        let (dir, store) = create();
        let pin = store.repo();
        let txn = crate::store::immediate(&store.db).unwrap();
        txn.delete_table(redb::TableDefinition::<&[u8], &[u8]>::new(Record::TABLE))
            .unwrap();
        txn.commit().unwrap();
        store.close().unwrap();
        assert!(matches!(
            Store::check(&dir.0, pin, scratch),
            Err(StoreError::FolderCorrupt(_))
        ));
        Store::recover_derived(&dir.0, pin, Options::default()).unwrap();
        let store = Store::open(&dir.0, pin, Options::default(), &|| None).unwrap();
        assert!(matches!(
            store.reader().folder(View::attached),
            Err(StoreError::FolderCorrupt(_))
        ));
    }

    #[test]
    fn check_requires_identical_kept_keys_lengths_and_hashes() {
        for damage in 0..4 {
            let (_dir, mut store) = create();
            let (key, _) = vector(Length::TABLE);
            match damage {
                0 => store.test_edit_raw_row(Length::TABLE, &key, Some(&[1, 0, 0, 0, 2])),
                1 => store.test_edit_raw_row(Kept::TABLE, &key, None),
                2 => store.test_edit_raw_row(Length::TABLE, &key, None),
                _ => store.test_edit_raw_row(Kept::TABLE, &key, Some(&[1, 0, 0, 0, 1, 0])),
            }
            .unwrap();
            assert!(matches!(
                store.test_audit_primary(),
                Err(StoreError::FolderCorrupt(_))
            ));
        }
    }
}

#[test]
fn streamed_fingerprint_uses_all_short_reads_and_reports_errors() {
    use std::io::{Cursor, Error, ErrorKind, Read};
    struct Parts<'a>(&'a [u8], usize, bool);
    impl Read for Parts<'_> {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            if self.0.is_empty() && self.2 {
                return Err(Error::other("read"));
            }
            let n = out.len().min(self.1);
            self.0.read(&mut out[..n])
        }
    }
    let bytes: Vec<u8> = (0u8..=255).cycle().take(81_931).collect();
    for n in [0, 1, 31, 4096, 8192, 8193, bytes.len()] {
        let want = Fingerprint::of(&bytes[..n]);
        assert_eq!(Fingerprint::stream(Cursor::new(&bytes[..n])).unwrap(), want);
        for chunk in [3, 117, 1024] {
            assert_eq!(
                Fingerprint::stream(Parts(&bytes[..n], chunk, false)).unwrap(),
                want
            );
            assert_eq!(
                Fingerprint::stream(Parts(&bytes[..n], chunk, true))
                    .unwrap_err()
                    .kind(),
                ErrorKind::Other
            );
        }
    }
}
