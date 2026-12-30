//! Offline product commands and the same two paths on a live Reader.
#![cfg(unix)]

#[allow(dead_code)]
mod common;

use common::{
    Fixture, Running, WAIT, async_test,
    cli::{bare, done, refused_as, said},
    deve, hashes,
    host::grant::{AUTHOR, grant},
    ready,
    writes::end_host,
};
use deve_app::{
    device::{DeviceKey, Domain, KeyStore},
    snapshot,
};
use deve_ledger::{
    Response, State, decode_frame, encode, encode_frame, op_id, parse_frame,
    store::{
        DeviceSignError, FramePlan, Options, Point, Reader, RequestStatus, Store,
        codec::RequestKey,
        folder::{Fingerprint, Kept, Write},
        with_point_observer,
    },
};
use deve_model::{
    BranchId, Frontier, IntentId, IntentKey, NodeId, NodeKind, NodeRef, Op, OpId, Payload, Target,
    TreeMove,
};
use serde_json::{Value, json};
use std::{cell::RefCell, env, fs, path::PathBuf, process::Command, rc::Rc, time::Instant};

fn offline(f: &Fixture, name: &str) -> Command {
    let mut cmd = bare(f, &[name, "--repo", &f.pin(), "--store"]);
    cmd.arg(&f.store);
    if name == "backup" {
        cmd.args(["--to", "saved copy"]);
    }
    cmd
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn id(frame: &[u8]) -> OpId {
    op_id(parse_frame(frame).unwrap().body)
}

// Alternate DAGs, sign with two keys and use a clock whose order is
// deliberately wrong. Keep a pending frame for which there is no sequence.
fn history() -> (Fixture, Vec<Vec<u8>>) {
    let f = Fixture::initialized();
    let mut store = f.open();
    let key = DeviceKey::open(&f.device).unwrap();
    let genesis = f.genesis();
    let mut frames = vec![grant(f.repo, f.key(), 1, Frontier::root())];
    let mut add = |n, target, parents, auth_deps, payload| {
        let body = encode(&Op {
            rules: 1,
            repo: f.repo,
            target,
            branch: BranchId::MAIN,
            signer: f.key(),
            author: AUTHOR,
            grant: Some(genesis),
            intent: IntentId([n; 16]),
            parents,
            auth_deps,
            payload,
        });
        let frame = encode_frame(&body, &key.sign(Domain::OpSig, &body).unwrap());
        let result = store
            .deliver(&frame, &|| Some(u64::MAX - u64::from(n)))
            .unwrap();
        assert_eq!(result, Response::New(State::Admitted), "operation {n}");
        frames.push(frame);
        op_id(&body)
    };
    let new = add(
        2,
        Target::Tree,
        Frontier::root(),
        [genesis].into(),
        Payload::Move(TreeMove {
            child: NodeRef::New(NodeKind::Doc),
            new_parent: NodeId::ROOT,
            name: "one.md".into(),
        }),
    );
    let doc = NodeId(new.0);
    let a = add(
        3,
        Target::Doc(doc),
        Frontier::root(),
        [new].into(),
        Payload::Insert {
            pos: 0,
            text: "雪\n\"β\"".into(),
        },
    );
    add(
        4,
        Target::Tree,
        [new].into(),
        Frontier::root(),
        Payload::Move(TreeMove {
            child: NodeRef::Existing(doc),
            new_parent: NodeId::ROOT,
            name: "two.md".into(),
        }),
    );
    let b = add(
        5,
        Target::Doc(doc),
        [a].into(),
        Frontier::root(),
        Payload::Delete { pos: 0, len: 1 },
    );
    add(
        6,
        Target::Doc(doc),
        [b].into(),
        Frontier::root(),
        Payload::Undo {
            target: IntentKey {
                author: AUTHOR,
                intent: IntentId([5; 16]),
            },
        },
    );
    let waiting = grant(f.repo, f.key(), 7, [OpId([99; 32])].into());
    assert_eq!(
        store.deliver(&waiting, &|| None).unwrap(),
        Response::New(State::Parked)
    );
    frames.push(waiting);
    store.close().unwrap();
    (f, frames)
}

fn lines(bytes: &[u8]) -> Vec<Value> {
    assert!(bytes.ends_with(b"\n"));
    std::str::from_utf8(bytes)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn export_keeps_every_field_and_the_original_order() {
    let (f, frames) = history();
    let before = hashes(&f.store);
    let mut wrong = bare(&f, &["export", "--repo", &"00".repeat(32), "--store"]);
    wrong.arg(&f.store);
    let (rc, out, err) = said(wrong);
    assert_eq!((rc, out.as_str()), (1, ""));
    assert!(err.contains("PinMismatch"), "{err}");
    let out = done(offline(&f, "export"));
    assert_eq!(hashes(&f.store), before);
    let rows = lines(out.as_bytes());
    assert_eq!(rows.len(), 8);
    assert_eq!(
        rows[0],
        json!({
            "format":"deve-export","version":1,"repo":f.pin(),"per_dag":"0","ordered":"6","unadmitted":"1"
        })
    );
    let doc = hex(&id(&frames[1]).0);
    let grant = json!({
        "kind":"grant","grantee":hex(&f.key().0),"label":"device","caps":31,
        "authors":[{"actor":hex(&AUTHOR.0),"kind":"person","label":"Alice"}],
        "main":true,"proposals":"any","lease_term":"0","enrolment":null
    });
    let root = hex(&NodeId::ROOT.0);
    let payloads = [
        grant.clone(),
        json!({"kind":"move","child":"new_doc","new_parent":root,"name":"one.md"}),
        json!({"kind":"insert","pos":0,"text":"雪\n\"β\""}),
        json!({"kind":"move","child":doc,"new_parent":root,"name":"two.md"}),
        json!({"kind":"delete","pos":0,"len":1}),
        json!({"kind":"undo","target":{"author":hex(&AUTHOR.0),"intent":"05".repeat(16)}}),
        grant,
    ];
    let seq = [
        Some("0"),
        Some("0"),
        Some("0"),
        Some("1"),
        Some("1"),
        Some("2"),
        None,
    ];
    let targets = ["repository", "tree", &doc, "tree", &doc, &doc, "repository"];
    let deps = |set: Frontier| set.iter().map(|i| hex(&i.0)).collect::<Vec<_>>();
    for (i, frame) in frames.iter().enumerate() {
        let (decoded, signature) = decode_frame(frame).unwrap();
        let op = decoded.op;
        let time = match i {
            0 => Some(1),
            6 => None,
            _ => Some(u64::MAX - i as u64 - 1),
        };
        assert_eq!(
            rows[i + 1],
            json!({
                "id":hex(&decoded.id.0),"frame":hex(frame),"signature":hex(signature),
                "rules":1,"repo":f.pin(),"target":targets[i],"branch":hex(&BranchId::MAIN.0),
                "author":hex(&op.author.0),"intent":hex(&op.intent.0),"signer":hex(&op.signer.0),
                "grant":op.grant.map(|id| hex(&id.0)),"parents":deps(op.parents),
                "auth_deps":deps(op.auth_deps),"payload":payloads[i],
                "state":if i == 6 {"parked"} else {"admitted"},
                "reason":if i == 6 {Some("MissingDependency")} else {None},
                "seq":seq[i],"received_ms":time.map(|t|t.to_string())
            }),
            "op {i}"
        );
    }
}

#[test]
fn backup_reopens_with_text_receipt_and_pending_original() {
    let (f, frames) = history();
    // Optional local tables can change without a delivery commit. Cross
    // the copy batch size in the middle of one table, including non-UTF-8.
    enum NoPlan {}
    impl FramePlan for NoPlan {
        fn frame_count(&self) -> usize {
            match *self {}
        }
        fn body(&self, _: usize) -> deve_ledger::store::Result<Op> {
            match *self {}
        }
        fn sign(&mut self, _: usize, _: &[u8]) -> Result<[u8; 64], DeviceSignError> {
            match *self {}
        }
    }
    let doc = NodeId(id(&frames[1]).0);
    let mut writer = f.open();
    let kept = [0xff, 0x80, 0x81].map(|b| Kept(vec![b; 2 * 1024 * 1024]));
    let slot = |copy: &Kept| (doc, Fingerprint::of(&copy.0).hash);
    writer
        .write_folder::<NoPlan, _>(&|| None, |_, _, changes| {
            use deve_ledger::store::folder::{Answer, FileId, Folder, Strategy};
            changes.set(
                [1; 16],
                &Folder {
                    attached: false,
                    path: b"/old".to_vec(),
                    root: FileId {
                        inode: 1,
                        birth: None,
                    },
                    strategy: Strategy::Exchange,
                    can_ask: false,
                    identity: false,
                    author: AUTHOR,
                    halt: None,
                    answer: Answer::None,
                    run: [2; 16],
                    next: None,
                },
            )?;
            for copy in &kept {
                changes.set(slot(copy), copy)?;
            }
            Ok(Write::Rows(()))
        })
        .unwrap();
    writer.close().unwrap();
    let before = hashes(&f.store);
    let saved = f.base.path().join("saved copy");
    assert_eq!(done(offline(&f, "backup")), "");
    assert_eq!(hashes(&f.store), before);
    assert!(saved.join("ledger.sums").is_file());
    let contents = hashes(&saved);
    assert_eq!(said(offline(&f, "backup")).0, 1);
    assert_eq!(hashes(&saved), contents);
    let mut check = bare(&f, &["check", "--repo", &f.pin(), "--store"]);
    check.arg(&saved);
    done(check);
    let original = f.open();
    let copy = Store::open(&saved, f.repo, Options::default(), &|| None).unwrap();
    for bytes in &kept {
        let restored = copy
            .reader()
            .folder(|view| view.get::<Kept>(slot(bytes)))
            .unwrap()
            .unwrap();
        assert!(restored == *bytes);
    }
    assert_eq!(original.text(&doc).unwrap().unwrap(), "雪\n\"β\"");
    assert_eq!(copy.text(&doc).unwrap(), original.text(&doc).unwrap());
    let key = RequestKey {
        creating_key: f.key(),
        request_id: [1; 16],
    };
    let digest = f.entry(1, &frames[0]).digest;
    let expected = original.request_status(key, digest).unwrap();
    assert!(matches!(expected, RequestStatus::Receipt(_)));
    assert_eq!(copy.request_status(key, digest).unwrap(), expected);
    let export = |store: &Store| {
        let mut out = Vec::new();
        snapshot::export(&store.reader(), &mut out).unwrap();
        out
    };
    assert_eq!(export(&copy), export(&original));
    for name in ["export", "backup"] {
        let (rc, out, err) = said(offline(&f, name));
        assert_eq!((rc, out.as_str()), (1, ""));
        assert!(err.contains("StoreLocked"), "{err}");
    }
    original.close().unwrap();
    copy.close().unwrap();
}

/// The process of a device and an offline copy need the same store, and the later one gives way.
#[test]
fn a_running_host_and_an_offline_copy_exclude_each_other() {
    let f = Fixture::initialized();
    let host = ready(&f, deve());
    for name in ["export", "backup"] {
        let (exit, out, err) = said(offline(&f, name));
        assert_eq!((exit, out.as_str()), (1, ""));
        assert!(err.contains("StoreLocked"), "{err}");
    }
    drop(host);

    let status = || f.command(&["repo", "status"]);
    Store::with_checked_reader(
        &f.store,
        f.repo,
        |_| tempfile::tempfile_in(f.base.path()),
        |reader| {
            refused_as(status(), "repo status", "StoreLocked");
            // The process that it started goes on without this store.
            async_test(end_host(&f));
            snapshot::export(reader, &mut Vec::new())
        },
    )
    .unwrap();

    for name in ["export", "backup"] {
        done(offline(&f, name));
    }
    assert!(f.base.path().join("saved copy/ledger.redb").exists());
}

// Commit after the reader pins its snapshot but before it visits any row.
fn across_commit(store: Store, frame: Vec<u8>, read: impl FnOnce(&Reader)) -> Store {
    let reader = store.reader();
    let writer = Rc::new(RefCell::new(store));
    let hot = writer.clone();
    let added = id(&frame);
    with_point_observer(
        move |point, n| {
            if point == Point::ReaderSnapshot && n == 1 {
                assert_eq!(
                    hot.borrow_mut().deliver(&frame, &|| None).unwrap(),
                    Response::New(State::Admitted)
                );
            }
        },
        || read(&reader),
    );
    let store = Rc::into_inner(writer).unwrap().into_inner();
    assert_eq!(store.state(&added).unwrap(), Some(State::Admitted));
    store
}

#[test]
fn a_rebuilt_prefix_and_live_suffix_share_one_cut() {
    let (f, frames) = history();
    let mut store = f.open();
    store.rebuild_derived().unwrap();
    // A retained commit in descending DAG order, overlapping both old
    // prefixes. The delivery order also matters inside this one batch.
    let key = DeviceKey::open(&f.device).unwrap();
    let later = [2, 3].map(|i| {
        let mut op = decode_frame(&frames[i]).unwrap().0.op;
        op.intent = IntentId([20 + i as u8; 16]);
        let body = encode(&op);
        encode_frame(&body, &key.sign(Domain::OpSig, &body).unwrap())
    });
    assert_eq!(
        store
            .deliver_batch(&[&later[0], &later[1]], &|| None)
            .unwrap(),
        [Response::New(State::Admitted); 2]
    );
    let first = grant(f.repo, f.key(), 8, [f.genesis()].into());
    let second = grant(f.repo, f.key(), 9, [id(&first)].into());
    let third = grant(f.repo, f.key(), 10, [id(&second)].into());
    store.deliver(&first, &|| None).unwrap();
    let mut out = Vec::new();
    let store = across_commit(store, second.clone(), |reader| {
        snapshot::export(reader, &mut out).unwrap()
    });
    let rows = lines(&out);
    assert_eq!(
        (rows[0]["per_dag"].as_str(), rows[0]["ordered"].as_str()),
        (Some("6"), Some("3"))
    );
    let order = [0, 1, 3, 2, 4, 5]
        .map(|i| hex(&frames[i]))
        .into_iter()
        .chain(later.iter().map(|frame| hex(frame)))
        .chain([hex(&first), hex(&frames[6])]);
    assert!(
        rows[1..]
            .iter()
            .map(|line| line["frame"].as_str().unwrap())
            .eq(order)
    );
    assert!(snapshot::export(&store.reader(), &mut [0; 9][..]).is_err());

    let path = f.base.path().join("live");
    let store = across_commit(store, third.clone(), |reader| {
        snapshot::backup(reader, &path).unwrap()
    });
    let copy = Store::open(&path, f.repo, Options::default(), &|| None).unwrap();
    assert_eq!(copy.state(&id(&second)).unwrap(), Some(State::Admitted));
    assert_eq!(copy.state(&id(&third)).unwrap(), None);
    copy.close().unwrap();
    store.close().unwrap();
}

fn staging_directory(parent: &std::path::Path) -> PathBuf {
    fs::read_dir(parent)
        .unwrap()
        .map(Result::unwrap)
        .find(|e| {
            e.file_name()
                .as_encoded_bytes()
                .starts_with(b".deve-backup-")
        })
        .unwrap()
        .path()
}

// A request which vanishes during a copy need not move the delivery tip.
// Damage only the staged database between its creation and verification.
#[test]
fn losing_a_receipt_at_the_same_position_prevents_publication() {
    use redb::{Database, TableDefinition};
    let f = Fixture::initialized();
    let store = f.open();
    let path = f.base.path().join("live");
    let parent = f.base.path().to_owned();
    let result = with_point_observer(
        move |point, _| {
            if point == Point::OpenDirectorySyncBefore {
                let db = Database::open(staging_directory(&parent).join("ledger.redb")).unwrap();
                let tx = db.begin_write().unwrap();
                tx.open_table(TableDefinition::<&[u8], &[u8]>::new("requests"))
                    .unwrap()
                    .retain(|_, _| false)
                    .unwrap();
                tx.commit().unwrap();
                db.close().unwrap();
            }
        },
        || snapshot::backup(&store.reader(), &path),
    );
    assert!(
        matches!(
            result,
            Err(deve_ledger::store::StoreError::StoreCorrupt(
                "backup differs from snapshot"
            ))
        ),
        "{result:?}"
    );
    assert!(!path.exists());
    assert!(store.reader().initialized().unwrap());
    store.close().unwrap();
}

#[test]
fn a_racing_empty_directory_is_not_replaced() {
    let f = Fixture::initialized();
    let store = f.open();
    let path = f.base.path().join("live");
    let race = path.clone();
    let result = with_point_observer(
        move |point, _| {
            if point == Point::SumsRenameAfter {
                fs::create_dir(&race).unwrap();
            }
        },
        || snapshot::backup(&store.reader(), &path),
    );
    assert!(result.is_err());
    assert!(fs::read_dir(&path).unwrap().next().is_none());
    let parent = f.base.path().to_owned();
    let result = with_point_observer(
        move |point, _| {
            if point == Point::SumsRenameAfter {
                let stage = staging_directory(&parent);
                fs::rename(&stage, parent.join("moved")).unwrap();
                fs::create_dir(&stage).unwrap();
                // The final witness sync can still succeed at this name.
                fs::copy(parent.join("moved/ledger.sums"), stage.join("ledger.sums")).unwrap();
                fs::write(stage.join("other"), b"foreign").unwrap();
            }
        },
        || snapshot::backup(&store.reader(), &f.base.path().join("other copy")),
    );
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("staging directory changed")
    );
    assert!(!f.base.path().join("other copy").exists());
    assert_eq!(
        fs::read(staging_directory(f.base.path()).join("other")).unwrap(),
        b"foreign"
    );
    assert!(store.reader().initialized().unwrap());
    store.close().unwrap();
}

#[test]
fn an_interrupted_backup_has_no_final_name() {
    const CHILD: &str = "DEVE_TEST_COPY_IN";
    if let Some(dir) = env::var_os(CHILD) {
        let dir = PathBuf::from(dir);
        let desc = common::descriptor();
        let pin = deve_ledger::repo_id(&desc.root_key, &desc.nonce);
        let store = Store::open(&dir.join("store"), pin, Options::default(), &|| None).unwrap();
        with_point_observer(
            |point, _| {
                if point == Point::SumsRenameAfter {
                    // Stop without unwinding at the copy's last close.
                    std::process::exit(79);
                }
            },
            || snapshot::backup(&store.reader(), &dir.join("saved copy")),
        )
        .unwrap();
        panic!("backup never closed its verified copy");
    }
    let f = Fixture::initialized();
    std::os::unix::fs::symlink(&f.store, f.base.path().join("source")).unwrap();
    let inside = bare(
        &f,
        &[
            "backup",
            "--store",
            "store",
            "--repo",
            &f.pin(),
            "--to",
            "source/copy",
        ],
    );
    let (rc, _, err) = said(inside);
    assert_eq!(rc, 1, "{err}");
    assert!(err.contains("inside the store"), "{err}");
    assert!(!f.store.join("copy").exists());
    let mut child = Command::new(env::current_exe().unwrap());
    child
        .args(["--exact", "an_interrupted_backup_has_no_final_name"])
        .env(CHILD, f.base.path());
    let out = Running::spawn(child).output(Instant::now() + WAIT);
    assert_eq!(out.status.code(), Some(79), "{out:?}");
    assert!(!f.base.path().join("saved copy").exists());
    assert!(
        staging_directory(f.base.path())
            .join("ledger.sums")
            .is_file()
    );
    done(offline(&f, "backup"));
    // Exercise the documented restore without opening the saved copy for writing.
    let before = hashes(&f.base.path().join("saved copy"));
    done(bare(
        &f,
        &[
            "backup",
            "--store",
            "saved copy",
            "--repo",
            &f.pin(),
            "--to",
            "restored",
        ],
    ));
    done(bare(
        &f,
        &["check", "--store", "restored", "--repo", &f.pin()],
    ));
    assert_eq!(hashes(&f.base.path().join("saved copy")), before);
}
