use super::*;
use crate::{
    TreeCommand, TreeState,
    backup::{Backup, example},
    files::tests::Scratch,
};
use deve_editor::Swap;
use deve_model::{NodeKind, request::record_checksum};
use std::fs::File;

fn write(files: &Files, id: u8, backup: &Backup) -> PathBuf {
    let path = files.path().join(format!(
        "{}{}.bak",
        prefix(backup.repo, backup.address),
        hex(&[id; 16])
    ));
    let mut data = vec![];
    backup.write_with(&mut data, &backup.takes).unwrap();
    fs::write(&path, data).unwrap();
    path
}

fn command(files: &Files, repo: RepoId, id: u8) -> TreeEntry {
    let (row, bytes) = commands::sample(
        id,
        repo,
        TreeCommand::Create {
            parent: NodeId::ROOT,
            kind: NodeKind::Doc,
            name: "新😀\n页".into(),
        },
    );
    files
        .claim_commands(repo)
        .unwrap()
        .give(&row, &bytes)
        .unwrap();
    row
}

fn refuse(files: &Files, repo: RepoId, id: u8) -> PathBuf {
    let (row, bytes) = commands::sample(
        id,
        repo,
        TreeCommand::Delete {
            node: NodeId([9; 32]),
        },
    );
    assert!(
        files
            .record(row.key, row.id, row.digest, &bytes, None)
            .unwrap()
            .is_none()
    );
    let stem = format!("{}-{}-", hex(&row.key.0), hex(&row.id));
    files
        .rejected()
        .unwrap()
        .into_iter()
        .find(|r| {
            r.path()
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with(&stem)
        })
        .unwrap()
        .path()
        .to_path_buf()
}

fn sizes(overview: &Overview, files: &Files) {
    for row in &overview.documents {
        let saved = files.saved(row.repo, row.address).unwrap();
        assert_eq!(saved.texts.len(), row.texts.len());
        for (k, s) in saved.texts.iter().zip(&row.texts) {
            assert!(s.perhaps && k.perhaps && k.edit.is_none());
            assert_eq!(s.come, k.words.iter().map(|w| w.come.len()).sum::<usize>());
            assert_eq!(s.gone, k.words.iter().map(|w| w.gone.len()).sum::<usize>());
        }
    }
}

#[test]
fn overview_agrees_with_saved_and_leaves_the_live_window_alone() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let mut a = example();
    a.entries[0].text.words.push(Swap {
        gone: "字".into(),
        come: "x".into(),
    });
    let first = write(&files, 1, &a);
    let b = Backup {
        address: Address {
            branch: BranchId([9; 16]),
            doc: NodeId([5; 32]),
        },
        ..example()
    };
    let c = Backup {
        repo: RepoId([2; 32]),
        ..example()
    };
    write(&files, 2, &a);
    write(&files, 3, &c);
    let (mut window, prior) = files.claim(b.repo, b.address).unwrap();
    assert!(prior.is_empty());
    window.save(&b).unwrap();
    let t = command(&files, c.repo, 7);
    let mut other = command(&files, a.repo, 9);
    other = files
        .claim_commands(a.repo)
        .unwrap()
        .change(&other, TreeState::Abandoned)
        .unwrap();
    let rejected = refuse(&files, c.repo, 11);

    let page = files.overview().unwrap();
    assert!(!page.more && page.unreadable.is_empty());
    assert_eq!(
        page.documents
            .iter()
            .map(|r| (r.repo, r.address, r.open, r.texts.len()))
            .collect::<Vec<_>>(),
        [
            (a.repo, a.address, false, 2),
            (b.repo, b.address, true, 1),
            (c.repo, c.address, false, 1)
        ]
    );
    let size = &page.documents[0].texts[0];
    assert_eq!(size.modified, first.metadata().unwrap().modified().unwrap());
    assert_eq!((size.gone, size.come), (4, 8));
    sizes(&page, &files);
    let [r] = page.rejected.as_slice() else {
        panic!("missing refusal");
    };
    assert_eq!(r.record.path(), rejected);
    assert_eq!(
        (r.repo, r.method, r.node, r.code),
        (
            c.repo,
            CommandMethod::TreeDelete,
            Some(NodeId([9; 32])),
            Code::RequestConflict
        )
    );
    assert_eq!(r.record.read().unwrap().code, r.code);
    assert_eq!(page.commands, [other, t]);
    assert_eq!(
        page.commands,
        [a.repo, c.repo]
            .into_iter()
            .flat_map(|repo| files.commands(repo).unwrap().entries)
            .collect::<Vec<_>>()
    );
    assert_eq!(files.overview().unwrap(), page);
    drop(window);
    let now = files.overview().unwrap();
    assert!(!now.documents[1].open);
    let (_next, roots) = files.claim(b.repo, b.address).unwrap();
    assert_eq!(roots, [b]);
}

#[test]
fn a_mebibyte_with_nul_and_emoji_is_counted_in_bytes_and_marked() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let mut b = example();
    let text = format!("😀\0{}", "x".repeat((1 << 20) - 5));
    b.entries[0].text.words[0].come.clone_from(&text);
    assert!(!b.entries[0].text.perhaps);
    write(&files, 7, &b);
    let page = files.overview().unwrap();
    let size = &page.documents[0].texts[0];
    assert_eq!(size.come, 1 << 20);
    assert!(size.perhaps);
    let saved = files.saved(b.repo, b.address).unwrap();
    assert!(saved.texts[0].perhaps);
    assert_eq!(saved.texts[0].words[0].come, text);
}

#[test]
fn replaced_or_vanished_between_enumeration_and_open() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let mut b = example();
    let path = write(&files, 1, &b);
    let second = write(&files, 2, &b);
    let old = Names::list(files.path()).unwrap();
    b.entries[0].text.words[0].come = "changed completely".into();
    let new = write(&files, 3, &b);
    fs::rename(new, &path).unwrap();
    let page = files.overview_from(old).unwrap();
    assert_eq!(page.documents[0].texts[0].come, "changed completely".len());
    assert_eq!(
        page.documents[0].texts[0].modified,
        path.metadata().unwrap().modified().unwrap()
    );
    let old = Names::list(files.path()).unwrap();
    fs::remove_file(second).unwrap();
    let page = files.overview_from(old).unwrap();
    assert!(page.unreadable.is_empty());
    assert_eq!(page.documents[0].texts.len(), 1);
    sizes(&page, &files);
}

#[test]
fn the_bound_counts_documents_records_commands_and_unreadable_paths_together() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let a = example();
    write(&files, 1, &a);
    command(&files, a.repo, 2);
    refuse(&files, a.repo, 3);
    for n in 0..9_997 {
        fs::write(files.path().join(format!("foreign-{n}")), []).unwrap();
    }
    for more in [false, true] {
        if more {
            fs::write(files.path().join("one-more"), []).unwrap();
        }
        let page = files.overview().unwrap();
        assert_eq!(page.more, more);
        assert_eq!(page.documents.len(), 1);
        assert_eq!(page.commands.len(), 1);
        assert_eq!(page.rejected.len(), 1);
        assert_eq!(page.unreadable.len(), 9_997);
    }
}

fn trio(files: &Files, n: u8) -> [PathBuf; 3] {
    let b = example();
    let row = command(files, b.repo, n);
    [
        write(files, n, &b),
        refuse(files, b.repo, n + 32),
        files.claim_commands(b.repo).unwrap().path(row.id),
    ]
}

fn image(files: &Files) -> BTreeMap<PathBuf, Vec<u8>> {
    fs::read_dir(files.path())
        .unwrap()
        .map(|item| {
            let path = item.unwrap().path();
            let bytes = fs::read(&path).unwrap();
            (path, bytes)
        })
        .collect()
}

fn newer(path: PathBuf) -> PathBuf {
    let mut data = fs::read(&path).unwrap();
    data.truncate(data.len() - 32);
    let record = path.extension().unwrap() == "rej";
    data[if record { 11 } else { 1 }] += 1;
    let sum = record_checksum(&data);
    data.extend(sum);
    fs::write(&path, data).unwrap();
    if !record {
        return path;
    }
    let name = path.file_name().unwrap().to_str().unwrap();
    let new = path.with_file_name(format!("{}{}.rej", &name[..98], hex(&sum)));
    fs::rename(path, &new).unwrap();
    new
}

#[test]
fn bad_files_are_named_by_reason_without_hiding_or_changing_the_rest() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let mut bad = BTreeMap::new();
    for path in trio(&files, 1) {
        let mut bytes = fs::read(&path).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(&path, bytes).unwrap();
        bad.insert(path, io::ErrorKind::InvalidData);
    }
    for path in trio(&files, 2) {
        let mut data = fs::read(&path).unwrap();
        data.truncate(data.len() / 2);
        fs::write(&path, data).unwrap();
        bad.insert(path, io::ErrorKind::InvalidData);
    }
    for path in trio(&files, 3) {
        bad.insert(newer(path), io::ErrorKind::Unsupported);
    }
    let foreign = tmp.0.join("unrelated.rej");
    fs::write(&foreign, b"not a client file").unwrap();
    bad.insert(foreign, io::ErrorKind::InvalidInput);
    let [_, rejected, _] = trio(&files, 4);
    let before = image(&files);
    let page = files.overview().unwrap();
    assert_eq!(image(&files), before);
    assert_eq!(page.unreadable.len(), 10);
    assert_eq!(
        page.unreadable.iter().cloned().collect::<BTreeMap<_, _>>(),
        bad
    );
    assert_eq!(page.documents.len(), 1);
    assert_eq!(page.documents[0].texts.len(), 1);
    sizes(&page, &files);
    assert_eq!(page.rejected.len(), 1);
    assert_eq!(page.rejected[0].record.path(), rejected);
    assert_eq!(page.commands.len(), 1);
    assert_eq!(page.commands[0].id, [4; 16]);
    assert!(!page.more);
}

#[cfg(unix)]
#[test]
fn an_unreadable_file_of_each_kind_leaves_the_others_available() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let tmp = Scratch::new();
    let other = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    fs::create_dir(&other.0).unwrap();
    let bad = trio(&files, 1);
    trio(&files, 2);
    // A published name occupied by a link cannot be used for recovery.
    for path in trio(&files, 3) {
        let away = other.0.join(path.file_name().unwrap());
        fs::rename(&path, &away).unwrap();
        symlink(&away, &path).unwrap();
    }
    let before = image(&files);
    let mut denied = BTreeSet::new();
    for path in &bad {
        fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
        // A privileged runner may still read the regular files. The
        // three linked names above stay unreadable in either case.
        if let Err(e) = File::open(path) {
            assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
            denied.insert(path.clone());
        }
    }
    let page = files.overview().unwrap();
    for path in &bad {
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0);
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    assert_eq!(image(&files), before);
    assert_eq!(page.unreadable.len(), 3 + denied.len());
    for path in &denied {
        assert!(
            page.unreadable
                .contains(&(path.clone(), io::ErrorKind::PermissionDenied))
        );
    }
    assert_eq!(page.documents.len(), 1);
    assert_eq!(
        page.documents[0].texts.len(),
        2 - usize::from(denied.contains(&bad[0]))
    );
    assert_eq!(
        page.rejected.len(),
        2 - usize::from(denied.contains(&bad[1]))
    );
    assert_eq!(
        page.commands.len(),
        2 - usize::from(denied.contains(&bad[2]))
    );
}

#[test]
fn a_claim_is_scoped_to_a_file_at_its_address() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let a = example();
    let mut b = example();
    b.address.branch = BranchId([9; 16]);
    write(&files, 7, &a);
    write(&files, 7, &b);
    let (_first, _) = files.claim(a.repo, a.address).unwrap();
    let page = files.overview().unwrap();
    assert_eq!(page.documents.len(), 2);
    for row in &page.documents {
        assert_eq!(row.texts[0].open, row.address == a.address);
    }
    let (_other, roots) = files.claim(b.repo, b.address).unwrap();
    assert_eq!(roots, [b]);
}

#[test]
fn a_file_added_after_listing_is_included() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let b = example();
    write(&files, 1, &b);
    let old = Names::list(files.path()).unwrap();
    write(&files, 2, &b);
    let page = files.overview_from(old).unwrap();
    assert_eq!(page.documents[0].texts.len(), 2);
    sizes(&page, &files);
}

#[test]
fn a_file_gone_between_equal_lists_is_retried() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let [backup, refusal, command] = trio(&files, 1);
    let names = Names::list(files.path()).unwrap();
    let paths = [backup, refusal, command];
    let bytes = paths.each_ref().map(|p| fs::read(p).unwrap());
    for path in &paths {
        fs::remove_file(path).unwrap();
    }
    let mut passes = 0;
    let page = files
        .recheck(names, || {
            passes += 1;
            if passes == 1 {
                for (path, data) in paths.iter().zip(&bytes) {
                    fs::write(path, data)?;
                }
            }
            Names::list(files.path())
        })
        .unwrap();
    assert_eq!(passes, 2);
    assert!(page.unreadable.is_empty());
    assert_eq!(page.documents.len(), 1);
    assert_eq!(page.commands.len(), 1);
    assert_eq!(page.rejected.len(), 1);
}

thread_local! {
    static READS: std::cell::RefCell<BTreeMap<PathBuf, usize>> = const { std::cell::RefCell::new(BTreeMap::new()) };
}

pub(super) fn read_at(path: &Path) {
    READS.with_borrow_mut(|m| *m.entry(path.to_owned()).or_default() += 1);
}

#[test]
fn foreign_names_do_not_restart_a_scan() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    trio(&files, 1);
    let names = Names::list(files.path()).unwrap();
    let mut passes = 0;
    let page = files
        .recheck(names, || {
            passes += 1;
            fs::write(files.path().join(format!("foreign-{passes}.tree")), [])?;
            Names::list(files.path())
        })
        .unwrap();
    assert_eq!(passes, 1);
    assert!(!page.changing);
    assert_eq!(
        page.unreadable,
        [(
            files.path().join("foreign-1.tree"),
            io::ErrorKind::InvalidInput
        )]
    );
    assert_eq!(page.documents.len(), 1);
}

#[test]
fn only_changed_files_are_read_again() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let stable = trio(&files, 1);
    let mut b = example();
    let replaced = write(&files, 2, &b);
    let mut passes = 0;
    READS.take();
    let page = files
        .recheck(Names::list(files.path()).unwrap(), || {
            passes += 1;
            if passes == 1 {
                b.entries[0].text.words[0].come = "replacement".into();
                let temp = write(&files, 4, &b);
                fs::rename(temp, &replaced)?;
                write(&files, 3, &b);
            }
            Names::list(files.path())
        })
        .unwrap();
    assert_eq!(passes, 2);
    assert!(!page.changing);
    assert_eq!(page.documents[0].texts.len(), 3);
    sizes(&page, &files);
    let reads = READS.take();
    assert_eq!(reads[&replaced], 2);
    for path in stable {
        assert_eq!(reads[&path], 1, "{path:?}");
    }
}

#[test]
fn the_fourth_change_returns_a_marked_page() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    trio(&files, 1);
    let b = example();
    let mut passes = 0;
    let page = files
        .recheck(Names::list(files.path()).unwrap(), || {
            passes += 1;
            write(&files, 1 + passes, &b);
            Names::list(files.path())
        })
        .unwrap();
    assert_eq!(passes, 4);
    assert!(page.changing && !page.more);
    assert_eq!(page.rejected.len(), 1);
    assert_eq!(page.commands.len(), 1);
    assert_eq!(page.documents[0].texts.len(), 4);
}

#[test]
fn persistent_disappearance_never_becomes_an_unreadable_file() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let paths = trio(&files, 1);
    let names = Names::list(files.path()).unwrap();
    for p in &paths {
        fs::remove_file(p).unwrap();
    }
    let mut passes = 0;
    let page = files.recheck(names, || {
        passes += 1;
        // The listing sees all three paths. The next read sees none.
        for p in &paths {
            fs::write(p, [])?;
        }
        let listed = Names::list(files.path())?;
        for p in &paths {
            fs::remove_file(p)?;
        }
        Ok(listed)
    });
    assert_eq!(passes, 4);
    let page = page.unwrap();
    assert!(page.changing);
    assert!(page.unreadable.is_empty());
}

#[test]
fn the_last_slot_counts_good_and_bad_backups() {
    for damaged in [false, true] {
        let tmp = Scratch::new();
        let files = Files::open(&tmp.0).unwrap();
        let path = write(&files, 1, &example());
        if damaged {
            fs::write(path, b"partial").unwrap();
        }
        // Fill the first rows with individual directory read errors, so
        // the backup needs exactly the last slot or the one beyond it.
        for preceding in [LIMIT - 1, LIMIT] {
            let list = || {
                Ok(Names::collect(
                    (0..preceding)
                        .map(|_| Err(io::ErrorKind::PermissionDenied.into()))
                        .chain(fs::read_dir(files.path())?),
                ))
            };
            let page = files.recheck(list().unwrap(), list).unwrap();
            assert_eq!(page.unreadable.len() + page.documents.len(), LIMIT);
            assert_eq!(page.more, preceding == LIMIT);
            assert_eq!(page.documents.len(), usize::from(!damaged && !page.more));
            assert_eq!(
                page.unreadable[0],
                (files.path().to_owned(), io::ErrorKind::PermissionDenied)
            );
        }
    }
}

#[test]
fn commands_follow_sequence_before_file_name() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let repo = example().repo;
    let store = files.claim_commands(repo).unwrap();
    for (seq, id) in [(1, 9), (2, 8), (2, 7)] {
        let (mut row, bytes) = commands::sample(
            id,
            repo,
            TreeCommand::Delete {
                node: NodeId([id; 32]),
            },
        );
        row.seq = seq;
        store.give(&row, &bytes).unwrap();
    }
    let rows = files.overview().unwrap().commands;
    assert_eq!(rows, files.commands(repo).unwrap().entries);
    assert_eq!(rows.iter().map(|r| r.id[0]).collect::<Vec<_>>(), [9, 7, 8]);
}

#[test]
fn reads_leave_names_bytes_and_times_untouched() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    trio(&files, 1);
    let private = files.path().join(format!(".client-{}.tmp", hex(&[7; 16])));
    fs::write(private, b"half").unwrap();
    let b = example();
    let before = image(&files);
    // Move the timestamps back even on a coarse clock. Directory mtime
    // also exposes a file created and unlinked during a read.
    let early = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(86_400);
    for path in before.keys() {
        if !path.ends_with("client.lock") {
            fs::OpenOptions::new()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(early)
                .unwrap();
        }
    }
    #[cfg(unix)]
    File::open(files.path())
        .unwrap()
        .set_modified(early)
        .unwrap();
    let times = || {
        before
            .keys()
            .map(PathBuf::as_path)
            .chain([files.path()])
            .map(|path| path.symlink_metadata().unwrap().modified().unwrap())
            .collect::<Vec<_>>()
    };
    let timestamps = times();
    let page = files.overview().unwrap();
    assert!(page.unreadable.is_empty());
    assert_eq!(page.rejected.len(), 1);
    page.rejected[0].record.read().unwrap();
    files.saved(b.repo, b.address).unwrap();
    files.commands(b.repo).unwrap();
    assert_eq!(image(&files), before);
    assert_eq!(times(), timestamps);
}

#[test]
fn oversized_files_are_named_without_loading_them() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let [backup, rejected, _] = trio(&files, 1);
    let record = Record::from_path(&rejected).unwrap();
    let bound = deve_protocol::limits::HostLimits::default()
        .wire
        .assemblies_bytes;
    // Exactly the budget gets as far as the checksum. One byte over
    // is declined at the open file's metadata, even for a sparse file.
    File::options()
        .write(true)
        .open(&rejected)
        .unwrap()
        .set_len(bound)
        .unwrap();
    assert_eq!(
        record.read().unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    for path in [&backup, &rejected] {
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_len(bound + 1)
            .unwrap();
    }
    assert_eq!(
        record.read().unwrap_err().kind(),
        io::ErrorKind::FileTooLarge
    );
    let page = files.overview().unwrap();
    assert_eq!(page.commands.len(), 1);
    assert_eq!(page.unreadable.len(), 2);
    for path in [backup, rejected] {
        assert_eq!(path.metadata().unwrap().len(), bound + 1);
        assert!(
            page.unreadable
                .contains(&(path, io::ErrorKind::FileTooLarge))
        );
    }
}
